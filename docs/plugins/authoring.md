# Writing Corlith plugins

This guide covers everything needed to write, package, sign, install and test a Corlith
plugin. The manifest format has its own reference: [manifest.md](manifest.md).

## Concepts

**Modules and plugins.** Corlith has two extension tiers that contribute through the same
registries (hooks, permissions, routes). *Modules* are Rust crates compiled into the
binary and fully trusted; the core is built from them. *Plugins* are third-party
WebAssembly components installed at runtime by an administrator, with no authority except
what was explicitly granted. This guide is about plugins.

**Sandbox.** A plugin is a WebAssembly component built for the `wasm32-wasip2` target
against the world in `wit/plugin.wit`. Every call into it (a hook or a request) gets a
fresh instance with its own memory, a fuel budget, a wall-clock deadline and a memory
ceiling. WASI is linked but locked down: no files, environment variables, arguments,
stdin, sockets or name lookup; stdout and stderr are discarded. Nothing survives between
calls except what the plugin stores through the `kv` capability.

**Deny by default.** The only way to reach host services is through host imports, and
each import is gated by a capability. A plugin requests capabilities in its manifest; the
administrator grants them when enabling it; the host checks the grant on every call. A
call without the capability fails with the error code `capability_denied` and never
reaches the service. Hook payloads are data too, so hooks are gated by the same
capabilities (see "Hooks and capabilities" below): a plugin receives an entity hook only
with `entity:read:<type>`, and its reply counts only with `entity:write:<type>`.

**The manifest is the whole registration.** `plugin.toml` lists every hook, route,
permission and capability. The administrator reviews it before any code runs, and the
plugin can register nothing else at runtime.

**Mount path.** A plugin's routes live under `/plugins/<id>/` (`/plugins/<id>` redirects
there). Its UI documents may only link and submit inside that mount.

## Anatomy of a plugin

A plugin project contains:

```
my_plugin/
  Cargo.toml      # a cdylib depending on corlith-plugin-sdk
  plugin.toml     # the manifest
  src/lib.rs      # the code
  assets/         # optional, packaged and signed with the plugin
```

The installable package is a `.tar.gz` holding `plugin.toml`, `plugin.wasm` (the
compiled component), optional `assets/**`, an optional software bill of materials
(`sbom.cdx.json`), an optional key-rotation statement (`plugin.rotation`) and, when signed,
`plugin.sig`. See [supply-chain.md](supply-chain.md) for the SBOM, reproducible builds and
key rotation.

## The manifest in brief

Full reference: [manifest.md](manifest.md). The keys are:

- Top level: `id` (identifier, also the namespace), `name`, `version` (semver),
  `description`, `author`, `license`, `api_version` (a supported interface version,
  currently `"0.2"` or `"0.1"`), `capabilities`, `dependencies` (other package ids with
  semver ranges; they grant no authority), `security_critical` (see "Hooks and
  capabilities"), `kind` (`"plugin"`, the default; `"theme"` is a theme package with a
  `theme` table and no code, see [the theme guide](../themes/authoring.md)) and the tables
  `hooks`, `routes`, `permissions` and `config` below. A plugin may offer pieces for the
  theme zones through the hook `<id>.piece` (manifest.md describes its reply).
- `hooks` (`[[hooks]]`): `name`, optional `priority` (`-1000..=1000`, default `0`, lower
  first).
- `routes` (`[[routes]]`): `method` (`GET`, `POST`, `PUT`, `PATCH` or `DELETE`), `path`
  (relative to the mount: `""`, `items`, `items/{id}`), `permission`.
- `permissions` (`[[permissions]]`): `id` (must start with `plugin.<id>.`), `title`,
  `description`, `restricted`.
- `config` (`[config.<key>]`): `type` (`string`, `integer`, `number` or `boolean`),
  `title`, `description`, `required`, `default`.
- `catalogues` (`[catalogues]`): interface catalogues by language, paths of `.ftl` files
  among the package's assets: `catalogues = { en = "locales/en.ftl", fr = "locales/fr.ftl" }`.
  See "Translating a package" below.

Unknown keys are errors. Text must not contain control or bidirectional-override
characters.

## Translating a package

A package translates its own texts with [Project Fluent](https://projectfluent.org)
catalogues, one per language, declared in `[catalogues]` and shipped as assets. Every message
id starts with `pkg-<id>-` (a package can never change Corlith's wording or another package's).
Today the catalogues translate the titles and descriptions of the package's permissions:

```ftl
# assets/locales/fr.ftl of the package `digest`
pkg-digest-permission-plugin-digest-view = Voir le résumé
pkg-digest-permission-plugin-digest-view-description = Voir le résumé des contenus récents.
```

(`pkg-<id>-permission-<permission id>`, dots and underscores written as hyphens, and the same
with `-description`.) Where a language has no message, the manifest's text is shown.

Catalogues are untrusted text and are checked when the package is read and again when the
running version's files are read: at most 128 KiB and 1,000 messages each, ids under the
package's prefix, plain text only (no markup, no control, bidirectional-override or invisible
formatting characters), only the `NUMBER` and `DATETIME` functions, references only to the
package's own messages, no cycles, and bounded expansion. A package whose catalogue fails is
refused. Messages are always shown as text.

## Capabilities

Request the smallest set that does the job, in the narrowest form (one entity type, one
host). Every requested capability must be granted or the plugin does not start. The
consent screen highlights the sensitive ones: `entity:read:<type>`, `entity:write:<type>`
and `http:fetch:<host>`.

Limits that apply to every import: a single plugin call may make at most 1,000 host calls
(the call is aborted beyond that); string keys and ids are at most 256 bytes; JSON going
in or out of the host is at most 1 MiB.

### `log`

Grants: writing to the site log at level trace, debug, info, warn or error, tagged with the
plugin id. Messages longer than 4 KiB are truncated and end with ` [truncated]`.

Does not grant: anything else. Without it, the SDK's `log::info` and friends silently do
nothing; `log::try_log` returns the `capability_denied` error.

### `kv`

Grants: get, set, delete and list string values in the plugin's own key/value namespace
(`plugin_<id>`). Keys are non-empty, at most 256 bytes, free of control characters and
otherwise opaque. Values are strings of at most 64 KiB. `list(prefix)` returns matching
keys sorted, at most 1,000.

Does not grant: any other namespace. The namespace comes from the host, not from the key,
so no key can reach another plugin's data. There are no transactions: two concurrent calls
doing read-modify-write on the same key can lose an update.

The data survives disable and upgrade. Uninstalling from the admin screen deletes it.

### `entity:read:<type>`

Grants, for exactly entity type `<type>`:

- `entity::get(type, id)`: the entity as JSON, or `None` when the id is not a UUID, does
  not exist or belongs to another entity type.
- `entity::query(type, filter)`: a page of entities, newest first.

Reads bypass the site's access rules: unpublished entities are returned too. If you show
entities to visitors, filter them yourself (see the worked example).

Does not grant: other entity types, writing, or anything about users, roles or settings.

Entity JSON:

```
{
  "id": "<uuid>", "entity_type": "content", "subtype": "article",
  "title": "...", "status": true, "owner_id": "<uuid>" | null, "language": "en",
  "fields": { "<field>": <value or array> }, "revision_id": "<uuid>",
  "created_at": "<RFC 3339>", "updated_at": "<RFC 3339>"
}
```

`status` is `true` when published. Empty fields are absent from `fields`.

Query filter: a JSON object (or `null` for everything) with only these optional keys;
any other key is refused:

| Key | Type | Meaning |
| --- | --- | --- |
| `subtype` | string | One subtype. |
| `subtypes` | array of strings | Several subtypes (combined with `subtype`). |
| `status` | boolean | Only published (`true`) or unpublished (`false`). |
| `title_contains` | string | Title substring. |
| `limit` | integer | Page size, clamped to 1–200; default 50. |
| `offset` | integer | Entities to skip. |

Result: `{ "items": [entity...], "total": <matches across all pages>, "limit": n, "offset": n }`.

### `entity:write:<type>`

Grants, for exactly entity type `<type>`:

- `entity::save(type, entity)`. Without `"id"` it creates: the object needs `subtype` and
  `title`, and may set `status` (default `false`), `owner_id`, `language` and `fields`;
  `entity_type` is always taken from the argument. With `"id"` it updates that entity:
  only `title`, `status`, `owner_id`, `language` and `fields` are changed (other keys are
  ignored), and an optional `revision_id` makes the save fail with a conflict if the
  entity changed since. Returns the saved entity. The revision log reads "Saved by plugin
  <id>".
- `entity::delete(type, id)`: fails with `not_found` if there is no such entity.

Saves run the normal entity pipeline, including the `entity.before_save` and `entity.saved`
hooks and field validation.

For a content type with **review stages** (`stage_set.*`, see the site builders guide) a
plugin's save never changes the item's published state or stage: only a move does, and plugins
make none. Such a save writes the item's current (published) version as it is; it fails with
a validation error on `status` if it tries to publish or unpublish, and it leaves a pending
version (a newer version waiting for review) as it is.

Does not grant: `entity::get` or `entity::query` (those need `entity:read:<type>`), or any
other entity type.

### `config:read`

Grants: `config::get(key)`, which returns a value of the plugin's own configuration
(documents named `plugin.<id>.<key>`).

Does not grant: writing configuration, or reading anything outside `plugin.<id>`.

When the manifest declares `[config.<key>]` entries, they are the plugin's configuration:
`config::get("<key>")` returns the stored value if it has the declared type, otherwise the
declared `default`, otherwise `None`; a stored value of the wrong type is never handed to
the plugin (it is logged and the default is used). A key the schema does not declare
returns `None`. A `required` setting without a `default` must hold a valid value before
the plugin can be enabled, and an upgrade that adds one needs review. Without any
`[config]` entries, `config::get` returns whatever is stored under the key (one or more
`.`-separated identifiers). Site builders set values as configuration documents named
`plugin.<id>.<key>` (for example through `corlith config export` and `corlith config
import`); hosts check a value with `Manifest::check_config_value` before storing it.

### `visitor:read`

Grants: the visitor's identity in hook payloads. Without it, the access, listing and
deletion hooks (`entity.<type>.access`, `restrict_query`, `before_delete`) give the plugin
`authenticated` (whether the visitor is signed in) instead of `account` and `roles`, and a
principal `context` reduced to `{kind, authenticated, admin, permissions}` (the visitor's
permissions on that entity type only), and a listing's `query` reduced to the `subtypes` it is
limited to (the owner, title search, conditions and paging are the visitor's own input);
`page.props` comes without the visitor's `menu`.
With it, those payloads arrive as the site built them. The reduction is made by the host
at delivery, whatever the payload; an altering reply cannot change the hidden values.

Does not grant: the visitor's `auth`, `flash`, `errors` or `old` page props (never
delivered), cookies or sessions.

### `http:fetch:<host>`

Grants: outbound requests through `http::fetch` / `http::get` to exactly the granted host
names. The host enforces, in order:

- The URL parses, uses `https` (plain `http` is refused), has no user info and no explicit
  port (not even `:443`). The fragment is dropped.
- The host is a DNS name (IP literals in any notation are refused) that is exactly one of
  the granted `http:fetch:<host>` names.
- Method is `GET`, `HEAD`, `POST`, `PUT`, `PATCH` or `DELETE` (any case).
- Request body at most 1 MiB. Header names are letters, digits, `-` and `_`; values must
  not contain CR, LF or NUL. The headers `host`, `connection`, `content-length`,
  `transfer-encoding`, `te`, `trailer`, `upgrade`, `keep-alive`, `expect`, `forwarded` and
  any `proxy-*` header are silently dropped.
- Every address the name resolves to must be public (no loopback, private, link-local,
  shared, documentation, multicast or reserved ranges, including IPv6 forms embedding
  them). The connection is pinned to those addresses (no second lookup).
- Redirects are not followed (a 3xx is returned to the plugin as is); no proxy is used.
- The request must finish within what remains of the call's deadline; the response body is
  at most 1 MiB.

Refused destinations return `capability_denied`; network failures return `unavailable`.

Does not grant: subdomains or parent domains of the granted host, other ports, or any
private network address.

## Hooks and capabilities

Hooks are named extension points with a JSON payload, shared by modules and plugins. The
SDK calls `Plugin::on_hook(hook, payload)` for each hook listed in the manifest that the
plugin may receive.

A hook payload is site data like any other, so every hook has a *class*: what its payload
carries and what a handler's reply can do. The rule (enforced in one place,
`corlith_plugin::hook_policy`):

| Hook class | Needed to receive it | Needed for the reply to count | What the plugin gets |
| --- | --- | --- | --- |
| Entity data of type `T` (`entity.T.…`, `subtype.T.…`, `field.T.…`) | `entity:read:T` | `entity:write:T` (to alter, veto or add errors/restrictions) | The payload. Without write the plugin only observes: its reply is ignored and its failure never vetoes. |
| Page props (`page.props`) | nothing | nothing | The shared props **without** the visitor's `auth`, `flash`, `errors` and `old`, and without `menu` unless `visitor:read` is granted. The reply may only add new keys; changing or removing an existing key, or setting a visitor key or one it was not shown, is refused. |
| The plugin's own namespace (`<id>.…`) | nothing | nothing | Calls addressed to this plugin only (not available for core namespaces such as `entity`, `page`, `user`). |
| Anything else | – | – | Refused: a hook no module classified is never delivered to a plugin. |

- Subscriptions are checked when a package is installed (against the requested
  capabilities: a plugin subscribing to `entity.content.before_save` must request
  `entity:read:content`, or it does not install) and whenever the plugin starts (against
  the grant). At dispatch the live classification and grant are checked again, so a hook a
  site withdraws stops being delivered at once.
- Only the scopes that name the entity type are available to plugins:
  `entity.<type>.<event>`, `entity.<type>.<subtype>.<event>` and
  `entity.<type>.<subtype>.<field>.normalize_field`. The broad forms (`entity.before_save`,
  `subtype.created`, `field_type.<type>.normalize_field`) are refused: what a plugin can see
  is then decided entirely by its manifest, and an entity type created later can never
  reach a plugin. A payload about another entity type is never delivered on a type's hook.
- **Addresses and menus** are typed the same way, one set per entity type with public pages
  (`content`, `term`): `path_alias.<type>.generate` (entity data, alter: the generated alias),
  `path.<type>.resolved` (entity data, notification after a page was served at an alias) and
  `menu_link.<type>.prepare` (entity data, alter: link titles only). So a plugin that may read
  only content never receives a term's alias or a menu link to a term: retitling term links
  needs `entity:read:term` (and `entity:write:term` for the reply to count).
  `menu_link.content.prepare` also carries the links to paths and other sites. The untyped
  names `path_alias.generate`, `path.resolved` and `menu_link.prepare` of earlier development
  builds are not delivered any more: subscribe to the typed names.
- An altering reply keeps the identity of what it alters: `entity_type`, `subtype`, `id`,
  `original`, `stage`, `pending` (and for field normalisation `field`, `field_type`,
  `settings`) may not change,
  and `entity.<type>.load` may not add, drop or reorder entities. A reply that tries is
  refused (through a vetoing hook, that fails the operation).
- **Account cards** (`entity.card.*`, with `entity:read:card`): a card's payloads carry the
  card — its id, its title (the display name), `owner_id` (the account's id) and the fields
  the site defined for cards — and nothing of the account itself: no username, address,
  password, status, roles or two-step state, which never leave the authority tables. A
  plugin granted `entity:read:card` reads every card's fields whatever their audience (the
  capability is the site's decision); `entity:write:card` lets it change card fields, never
  the account.
- Displaying and editing items have three entity events of their own (see
  `docs/ARCHITECTURE.md`, "Display"): `entity.<type>[.<subtype>].view_fields` (*collect*: reply
  `{"hidden": ["field", …]}` to hide fields from the viewer; a failure hides every field; for a
  translation the payload carries its `original`, and a field hidden on the original is hidden
  on every translation whatever the reply about the translation; `entity.load` payloads carry
  `originals`, keyed by translation id, which a reply may not change),
  `entity.<type>[.<subtype>].present` (*alter*: the reply's `items` may be reordered, left out,
  and given a plain-text `label` or `note`, a `label_position` and an `emphasis` from a fixed
  set; any other change — a key not offered, a value list, markup — refuses the reply and the
  item is shown with no fields) and `entity.<type>[.<subtype>].prepare_form` (*alter*: the
  reply's `components` may be reordered, left out when not required, given a plain-text
  `label`, `help` or `placeholder`, and made `required`, never optional; anything else
  refuses the form). Plugins cannot add presenters or inputs.
- Entity payloads carry `stage` (the review stage of the current revision, when the content
  type has stages) and `pending` (`{revision_id, stage}` of a newer version waiting for review);
  revision payloads carry `stage` and `parent_id` (the revision it was made from). A pending
  version's save runs `before_save`, `normalize_field` and `validate` like any save (the payload is
  the new version, `original` the latest one before it) but sends no `inserted`, `updated`,
  `saved` or `revision_created` notification: the item as stored did not change. Making it
  current is an ordinary update. `validate` refuses (key `status`) any save that would change a
  staged item's stage or published state without a move.
- The administrator's consent screen lists every hook with what it lets the plugin see and
  change (`PluginManager::review`), including what it learns about the visitor.
- Notifications and read-only deliveries (whose reply cannot change anything) run off the
  caller's path, in a bounded background lane *of the plugin's own* with a short deadline
  (`Limits::max_background_calls_per_plugin`, `background_timeout`); when a plugin's lane
  is full its own deliveries are dropped, logged and counted for that plugin
  (`PluginManager::admission_stats`). One plugin's slow subscribers never drop another
  plugin's notifications.

### What a failed delivery means

Every call is admitted in this order (`corlith_plugin::admission`): a fresh cached decision
(restriction hooks only, below); the plugin's circuit breaker; its own queue; its time
budget (`Limits::call_budget` per `call_budget_interval`, checked once the call has a
running slot and counting the calls still in flight, so queued calls cannot overshoot
it); then a shared lane for the hook class. Breaker, queue and budget are **partitioned by
the class of principal** the call is made for — anonymous (40 % of the budget),
unattributed (20 %), authenticated (20 %), privileged: administrators and the system
(20 %) — so anonymous traffic can only exhaust the anonymous share; the class comes from
the caller: the kernel derives it once per request from the request's principal and every
hook payload a plugin is handed during that request carries it (`principal_class`; an
explicit class, as in the access payload, is kept). It is admission data: delivered only
with `visitor:read`, and no reply can change it. Hooks fired outside a request (command
line, jobs) are unattributed. Restriction, veto and alter hooks have a reserved shared lane per
partition that waits instead of refusing; page decoration and plugin routes share one
lane that refuses at once when full (the decoration is skipped; `busy` from a shared lane
is never charged to a plugin). Admission state survives version swaps, disabling and
re-enabling, and the manager being rebuilt when the stored state changes.

What a failure means to the caller is decided per hook class, never by why it failed
(`corlith_plugin::FAILURE_TABLE`, `HookPolicy::on_failure`):

| Class | busy | suspended | timeout | trap | denied |
|---|---|---|---|---|---|
| `notify` (reply ignored) | ignore | ignore | ignore | ignore | ignore |
| `observe` (read-only delivery of any class) | ignore | ignore | ignore | ignore | ignore |
| `veto` (`before_delete`) | veto | veto | veto | veto | veto |
| `collect` (`validate`, `restrict_query`, `access`) | deny | deny | deny | deny | deny |
| `alter` (`before_save`, `normalize_field`, `load`, own hooks) | veto | veto | veto | veto | veto |
| `extend` (`page.props`) | skip | skip | skip | skip | skip |

*busy* covers a full queue and a used-up budget; *denied* a delivery the classification or
grant no longer allows. Security-relevant classes always fail closed: a deny or
restriction plugin that is overloaded or broken refuses, it never silently drops out. For
`skip`/`ignore` classes the host answers the bus with the unchanged payload; for the
others it returns the error, which the caller must treat as a refusal.

**The decision cache.** The decisions of `collect` and `veto` hooks on entities (`access`,
`restrict_query`, `validate`, `before_delete`) are cached per plugin, keyed by the plugin
version and its contents digest, the hook and the whole payload *as delivered* — the
entity with its revision or the query, and the minimised principal (a new payload field is
part of the key by construction). A fresh decision (`Limits::decision_ttl`, 5 s) answers
without running the plugin, so a popular page costs one call per TTL. When a call fails it
is answered as the failure table says (deny/veto); only a cached *refusal* younger than
`decision_stale_ttl` (60 s) may answer instead — a cached allow never answers a failed
call, so making a plugin fail (by exhausting one's own budget partition, say) never keeps
an old allow alive. Entries carry the shared decision epoch their call started in
(`PluginManager::observe_decision_epoch`, which the kernel calls once per request with the
epoch it keeps for every instance; `DECISION_INVALIDATING_EVENTS` lists the events that
must move it): only entries of the current epoch answer, and a decision made while the
epoch moved is not cached.
Every state change of the plugin clears its decisions. The kernel clears all of them when
any entity is saved or deleted, when a subtype changes, after every authority change
(roles, grants, accounts, configuration import) and when a plugin's settings are saved
(`PluginManager::invalidate_decisions`); those changes also move a shared epoch in their
own transaction, which every server instance checks once per request, so the first request
any instance serves after the commit decides again. A write to the plugin's own key/value data
from any call that is not itself a cached decision (a route, a notification, a direct call,
background delivery) forgets that plugin's cached decisions in that server process at once
(and a decision in flight is not cached); other server instances do not hear of it, so there
a decision based on the plugin's key/value data can be up to `decision_ttl` old, and a
write made inside a restriction hook does not clear the decisions of that same call. Write restriction hooks as pure functions of their payload and
configuration.

**When a security-critical plugin is not running.** A plugin that subscribes to `collect`,
`veto` or `alter` hooks on entities with the authority to influence them (or declares
`security_critical = true`) is *security-critical*; there is no opt-out, and the consent
screen says so (`PluginReview::security_critical`, `restrictions`, `disable_warning`).
While it is installed and meant to be enabled but not running — a dependency upgrade
suspended it, it failed to start at boot (missing or corrupt files, unmet dependencies),
its start probe failed, its signer was revoked or is no longer trusted, a reload elsewhere
could not start it — *denying stubs* answer its restriction hooks in its place, exactly as
a `suspended` failure would (deny or veto). Absence is never more permissive than
failure. The stubs go only when an administrator enables it again or explicitly disables
or uninstalls it. Disabling or uninstalling a security-critical plugin is refused by the
server unless every restriction it removes is confirmed, item by item (the plugins page
lists them with a checkbox each; `corlith plugin disable|uninstall <id>
--confirm-restriction <item>` repeats the option per item; `corlith plugin list` names them).

**What "restrictions never shrink without review" does not cover.** The rule compares what
manifests and grants show; it cannot see what a handler does. It does not catch:

- an upgrade that keeps a restriction hook but whose handler now always allows (or allows
  more): by its manifest it restricts exactly as much, so it is not a removal;
- the plugin's own settings or key/value data switching its enforcement off (an
  `enforce = false` setting, a flag it reads from its store): no version changes at all;
- site structure the hook names: a hook scoped to a subtype binds to the subtype's name
  (`entity.content.secret.access`), so renaming or deleting the subtype unbinds it. The site
  asks the plugin manager which enabled or held plugins would lose hooks that way
  (`PluginManager::subtype_subscribers`) before such a change. A type-level restriction
  hook (`entity.content.access`) sees every subtype and may branch on the subtype name in its
  payload, so a rename can lift it too: `PluginManager::type_restrictors` lists the enabled
  or held plugins with one for an entity type. `PluginManager::subtype_bindings` also lists
  disabled plugins and staged candidates that bind to the subtype, flagged as such, so the
  site can warn that enabling or approving them later would bind to nothing.

That is why upgrades of security-critical packages are staged for an administrator's
approval by default (`install_gate = "stage_security_critical"`) even when no restriction
is removed, and why their settings deserve the same care as role permissions.

- *Filter* hooks thread the payload through every handler in priority order; the value you
  return replaces it (within the rules above). A failing handler is logged and skipped
  (the value stays as it was), except where noted.
- *Event* hooks notify every handler; the returned value is ignored and a failure is only
  logged.

Hooks the core fires that plugins can subscribe to (`<type>` is an entity type such as
`content`; every entity hook also exists per subtype, `entity.<type>.<subtype>.<event>`):

| Hook | Kind | Payload | What a handler may do (with `entity:write:<type>` where it changes anything) |
| --- | --- | --- | --- |
| `page.props` | filter | Shared props of every page (`site`, props added by others; the visitor's `menu` only with `visitor:read`), without the visitor's `auth`, `flash`, `errors` and `old` | Add keys. |
| `entity.<type>.before_save` | filter, can veto | The entity about to be saved, plus `original` | Change `title`, `status`, `owner_id`, `language`, `fields`. Returning an error, or failing in any way, aborts the save. |
| `entity.<type>.validate` | collect, can veto | The entity, `original` and the core `errors` | Return `{"errors": {field: [message]}}` to add errors. |
| `entity.<type>.load` | filter | `{"entities": [...]}` after a read | Change `title`, `status`, `owner_id`, `language`, `fields` of each entity. |
| `entity.<type>.inserted` / `updated` / `saved` / `deleted` / `revision_created` / `revision_reverted` | event | The entity (and `original` / revision details) | React. |
| `entity.<type>.before_delete` | can veto | The entity about to be deleted | Fail to stop the delete. |
| `entity.<type>.restrict_query` | collect, can veto | `{entity_type, subtype, query, context}` (without `visitor:read`, `query` is only `{subtypes}`) | Return `{"restrictions": [...]}` (only ever ANDed). |
| `subtype.<type>.created` / `updated` / `deleted` / `renamed`, `field.<type>.created` / `updated` / `deleted` | event | Subtype or field definitions of `<type>` | React. |

The full payload table is the rustdoc of `corlith_entity::hooks`. The kernel's
`entity.access` filter fires only in the broad form today, so it is not available to
plugins until it is classified (see `docs/ROADMAP.md`).

Hook payloads and results are at most 1 MiB each, and results must be valid JSON. Because
`before_save` failures abort saves, keep those handlers small and fast.

## Tools (not yet for packages)

The site's own operations are being made **tools**: each declared once (a name `area.verb`, a
typed input and output with a JSON Schema, its permissions, whether it changes authority, whether
it can be undone, its audit action, its stability) and offered through the `corlith` command,
the web API (`POST /api/v1/tools/<name>`) and the agent interface (`POST /api/v1/agent`), with
the same checks through each. A package **cannot contribute tools yet**. The design (in
`docs/ARCHITECTURE.md`, "Tools") is that a package will declare its tools in its manifest and
that they will run in its sandbox, under its granted capabilities, as the caller — never with
the command line's authority — and never change authority. Until then, a package's commands and
routes are its own (`[[routes]]`), and the tools that exist are the site's, listed in
[docs/guide/tool-commands.md](../guide/tool-commands.md).

## The SDK

Add the guest SDK (`sdk/corlith-plugin-sdk` in the Corlith repository; it is not
published to a registry) as a path or git dependency. Everything a typical plugin needs is
in `corlith_plugin_sdk::prelude::*`:

`Plugin`, `register_plugin!`, `Request`, `Response`, `Principal`, `Error`, `Result`,
`Value`, `json!`, the modules `log`, `kv`, `entity`, `config`, `http`, and the UI types
`UiDocument`, `UiNode`, `Form`, `FormMethod`, `Input`, `NoticeLevel`, `SelectOption`,
`UI_CONTENT_TYPE`. The crate root also exports `KeyValue` and `FormField`, and re-exports
`serde` and `serde_json`.

### Entry points

```rust
pub trait Plugin: Default {
    fn on_hook(&self, hook: &str, payload: Value) -> Result<Value>;   // default: Ok(payload)
    fn on_request(&self, request: Request) -> Result<Response>;       // default: 404
}
register_plugin!(MyPlugin); // exports the component's entry points
```

A fresh `MyPlugin::default()` handles every call; do not rely on statics either (each call
is a fresh instance).

### Requests

```rust
pub struct Request {
    pub method: String,        // upper case, e.g. "POST"
    pub path: String,          // relative to the mount, no leading slash ("" for the mount)
    pub query: String,         // raw, without "?"
    pub headers: Vec<(String, String)>, // lowercase names, allow-listed
    pub body: Vec<u8>,         // at most 1 MiB
    pub principal: Principal,  // who is asking
}
request.header("accept")      // Option<&str>, case-insensitive
request.json::<T>()           // Result<T>, body as JSON (error code `invalid`)
request.form()                // Vec<(String, String)>, urlencoded body
request.query_pairs()         // Vec<(String, String)>, decoded query string
```

`Principal { user_id: Option<String>, permissions: Vec<String> }` with
`principal.has_permission("plugin.<id>.edit")`. `user_id` is `None` for anonymous
visitors. Administrators receive every registered permission. Plugins never see cookies,
sessions or tokens. A `POST` form of a UI document works for visitors who are not signed in
without anything from the plugin: the page that shows it starts the visitor's session. A page
without one sets no cookie (*written, awaiting independent verification*).

Forwarded request headers: `accept`, `accept-language`, `content-type`, `if-match`,
`if-none-match`, `if-modified-since`, `user-agent`. Nothing else.

Form bodies: the admin frontend submits UI forms as a JSON object. The host converts any
JSON-object body into `application/x-www-form-urlencoded` before calling the plugin:
strings as is, numbers and booleans as text (a checkbox arrives as `true`/`false`), `null`
as empty, arrays as repeated keys, nested objects as JSON text. So read submitted forms
with `request.form()`. A JSON body that is not an object (an array, a number) is passed
through unchanged.

### Responses

```rust
Response::ui(document)            // Result<Response>: a declarative UI page
Response::json(&value)            // Result<Response>: application/json
Response::text("hi")              // text/plain; charset=utf-8
Response::not_found()             // 404 text
Response::new(status, content_type, body)
response.with_status(201).with_header("cache-control", "no-store")
```

The host polices every response:

- Status must be 2xx, 4xx or 5xx (or an empty `304`): no redirects, no informational
  statuses. A UI document keeps its status (`2xx`, `4xx` or `5xx`).
- Only these headers survive: `content-type`, `cache-control`, `content-language`,
  `etag`, `last-modified` (values containing CR, LF or NUL are dropped), each at most
  once: a response repeating one of them (two `content-type`s, say) is refused. No
  cookies, no redirects (`location`), no security-policy overrides.
- Every response is per request, so `cache-control` is always private: `public`,
  `s-maxage` and unknown directives are dropped, `no-store` is kept as is, and a response
  without one gets `private, no-cache`.
- A non-empty body needs a content type, and it must be one of
  `application/vnd.corlith.ui+json`, `application/json`, `text/plain`, `text/csv`,
  `image/png`, `image/jpeg`, `image/gif` or `image/webp`. HTML, SVG and scripts are
  refused: plugins never ship code to browsers.
- The host adds `x-content-type-options: nosniff` and
  `content-security-policy: default-src 'none'; sandbox`.
- The body is at most 1 MiB.
- A UI document is validated (see below) and rendered as an admin page.

Forbidden headers are dropped silently. A bad status, a missing or forbidden content type,
an oversized body or an invalid UI document turns the response into a server error, logged
with the reason.

### Errors

`Error { code, message }`, with constants `Error::CAPABILITY_DENIED`, `Error::INVALID`,
`Error::NOT_FOUND`, `Error::PLUGIN` and helpers `Error::new(code, message)`,
`Error::invalid(message)`, `Error::plugin(message)`, `error.is_capability_denied()`.
JSON (de)serialization errors convert into `invalid` automatically, so `?` works on
`serde_json` results.

What happens when `on_request` returns an error:

| Code | Result |
| --- | --- |
| `invalid` | 422; the message is shown on the submitted form (field key `form`). Use this for visitor mistakes. |
| `not_found` | 404 page. |
| anything else | 500; the detail goes only to the site log. |

Errors from `on_hook` are always plugin faults (logged; see the hook table for the
effect). Errors coming back from host calls carry the host's code: `capability_denied`,
`invalid`, `too_large` (a key, value, body or result over its limit), `not_found`,
`validation` (input the host rejected, e.g. a bad query filter or entity), `conflict`
(stale `revision_id`), or `unavailable` (a server-side failure; the message is generic).
Propagating them with `?` from a request handler yields a 500 unless the code is `invalid`
or `not_found`; map them to `Error::invalid(..)` when the visitor should see why.

### Host functions

| Function | Capability |
| --- | --- |
| `log::trace/debug/info/warn/error(msg)`, `log::try_log(log::Level::Info, msg) -> Result<()>` | `log` |
| `kv::get(key) -> Result<Option<String>>`, `kv::set(key, value)`, `kv::delete(key)`, `kv::list(prefix) -> Result<Vec<String>>` | `kv` |
| `kv::get_json::<T>(key) -> Result<Option<T>>`, `kv::set_json(key, &value)` | `kv` |
| `entity::get(type, id) -> Result<Option<Value>>`, `entity::query(type, &filter) -> Result<Value>` | `entity:read:<type>` |
| `entity::save(type, &entity) -> Result<Value>`, `entity::delete(type, id) -> Result<()>` | `entity:write:<type>` |
| `config::get(key) -> Result<Option<Value>>` | `config:read` |
| `http::fetch(&http::Request { method, url, headers, body }) -> Result<http::Response>`, `http::get(url)` | `http:fetch:<host>` |

`http::Response` has `status: u16`, `headers: Vec<(String, String)>` and
`body: Vec<u8>`. The raw generated bindings live in `corlith_plugin_sdk::bindings`; use the
typed wrappers instead.

## Declarative UI documents

Plugins never send HTML or JavaScript. A route that shows something returns a
`UiDocument` with content type `application/vnd.corlith.ui+json` (`Response::ui` does
this). One generic admin page renders it; all text is plain text and is escaped.

Document: `{ "version": 1, "title": "...", "body": [node...] }`. `version` must be `1`
(`UI_VERSION`); `body` defaults to empty. Unknown fields are refused everywhere.

Nodes are tagged with `"type"`:

| `type` | Fields | Builder |
| --- | --- | --- |
| `heading` | `level` (1–6), `text` | `UiNode::heading(level, text)` |
| `text` | `text` | `UiNode::text(text)` |
| `key_value` | `items`: `[{ "key", "value" }]` | `UiNode::key_value([(k, v), ...])` |
| `table` | `columns`: `[string]`, `rows`: `[[string]]`; every row has exactly one cell per column | `UiNode::table(columns, rows)` |
| `notice` | `level` (`info`, `success`, `warning`, `error`), `text` | `UiNode::notice(NoticeLevel::Info, text)` |
| `link` | `text`, `href` | `UiNode::link(text, href)` |
| `form` | `action`, `method` (`GET` or `POST`, default `POST`), `fields`, `submit_label` | `UiNode::Form(Form::new(action, submit_label).field(name, label, input))` |
| `section` | optional `title`, `children` (nodes); the only node that nests | `UiNode::section(Some(title), children)` |

Form fields: `{ name, label, description (default ""), required (default false), input }`.
`Form::field` sets `description` to empty and `required` to false; build a `FormField`
directly to set them. `name` is a lowercase letter followed by lowercase letters, digits or
`_`, at most 64 bytes, unique within the form. Avoid naming a field `form`: that key
carries the form-level error message.

Inputs are tagged with `"kind"`:

| `kind` | Fields |
| --- | --- |
| `text` | `value` (default `""`), optional `max_length` |
| `textarea` | `value` |
| `number` | optional `value`, `min`, `max` (numbers) |
| `checkbox` | `checked` (default `false`) |
| `select` | `options`: `[{ "value", "label" }]` (at least one), optional `value` that must be one of the options |
| `email` | `value` |
| `url` | `value` |
| `hidden` | `value` (required) |

Limits:

- Serialized document at most 256 KiB.
- Sections nest at most 8 levels deep (the top-level body counts as level 1).
- At most 5,000 elements in total, counting every node plus table header and body cells,
  key/value items, form fields and select options.
- Every single text value (title, text, cells, keys, labels, option values, field values)
  at most 10,000 bytes.
- `href` and `action` at most 2,048 bytes.

Links and form actions must stay inside the plugin's mount. Accepted: a relative reference
such as `items/42`, `items/42?page=2`, `?page=2`, `#top` or `""`, resolved against the
mount (not against the current page), or an absolute path starting with `/plugins/<id>/`.
Path segments may contain only ASCII letters, digits, `-`, `_`, `.` and `~`. Refused:
schemes (`javascript:`, `https://...`), `//host`, any other absolute path (`/admin`),
empty, `.` or `..` segments, percent-encoding in the path, backslashes, whitespace and
control characters. Avoid trailing slashes on links to routes: `items/42/` does not match
the route `items/{id}`.

An invalid document is never rendered: the visitor gets a server error and the problems
are logged with their location (for example `ui.body[2].rows[0]`). Validate in tests with
`document.validate("/plugins/<id>/")`, which returns every problem.

## Worked example: a content digest

This plugin lists recently published content, shows a single item, exposes a JSON summary,
lets privileged users change the page heading, tidies whitespace in titles before content
is saved and counts saves.

### `plugin.toml`

```toml
id = "digest"
name = "Content digest"
version = "0.1.0"
description = "Lists recently published content, tidies titles on save and counts saves."
author = "Example Publisher"
license = "Apache-2.0"
api_version = "0.1"
capabilities = ["log", "kv", "config:read", "entity:read:content", "entity:write:content"]

# Only `content` entities: a plugin subscribes per entity type, and needs
# entity:read:content to receive them and entity:write:content for its changes to count.
[[hooks]]
name = "entity.content.before_save"
priority = 50

[[hooks]]
name = "entity.content.saved"

[[routes]]
method = "GET"
path = ""
permission = "plugin.digest.view"

[[routes]]
method = "GET"
path = "items/{id}"
permission = "plugin.digest.view"

[[routes]]
method = "GET"
path = "summary"
permission = "plugin.digest.view"

[[routes]]
method = "POST"
path = "settings"
permission = "plugin.digest.configure"

[[permissions]]
id = "plugin.digest.view"
title = "View the content digest"

[[permissions]]
id = "plugin.digest.configure"
title = "Configure the content digest"
description = "Change the heading of the digest page."
restricted = true

[config.page_size]
type = "integer"
title = "Items on the digest page"
description = "Between 1 and 50."
default = 10
```

### `Cargo.toml`

```toml
[package]
name = "digest"
version = "0.1.0"
edition = "2024"
publish = false

[lib]
crate-type = ["cdylib"]

[dependencies]
corlith-plugin-sdk = { path = "../corlith/sdk/corlith-plugin-sdk" }

[profile.release]
opt-level = "s"
lto = true
codegen-units = 1
strip = true
```

Adjust the `path` to your checkout of the Corlith repository. If the crate sits inside
another Cargo workspace, add an empty `[workspace]` table or list it as a member.

### `src/lib.rs`

```rust
//! Content digest: lists published content and tidies titles.

use corlith_plugin_sdk::prelude::*;

#[derive(Default)]
struct Digest;

const CONFIGURE: &str = "plugin.digest.configure";
const SAVES_KEY: &str = "saves";
const HEADING_KEY: &str = "heading";
const DEFAULT_HEADING: &str = "Recently published";
const DEFAULT_PAGE_SIZE: u64 = 10;
const MAX_HEADING_BYTES: usize = 80;

/// Collapse runs of whitespace and trim the ends. Pure, so it is unit-tested natively.
pub fn tidy_title(title: &str) -> String {
    title.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The `heading` field of a submitted form, validated.
pub fn parse_heading(form: &[(String, String)]) -> Result<String> {
    let heading = form
        .iter()
        .find(|(key, _)| key == "heading")
        .map(|(_, value)| value.trim().to_owned())
        .unwrap_or_default();
    if heading.is_empty() || heading.len() > MAX_HEADING_BYTES {
        return Err(Error::invalid(format!(
            "The heading is required and at most {MAX_HEADING_BYTES} bytes."
        )));
    }
    Ok(heading)
}

/// A string property of an entity, or "".
fn text(entity: &Value, key: &str) -> String {
    entity
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// `config:read`: the host applies the manifest's `default`; the fallback only guards
/// against a manifest without one.
fn page_size() -> Result<u64> {
    let configured = config::get("page_size")?.and_then(|value| value.as_u64());
    Ok(configured.unwrap_or(DEFAULT_PAGE_SIZE).clamp(1, 50))
}

fn saves() -> Result<u64> {
    Ok(kv::get_json::<u64>(SAVES_KEY)?.unwrap_or(0))
}

fn overview(request: &Request) -> Result<Response> {
    let heading = kv::get(HEADING_KEY)?.unwrap_or_else(|| DEFAULT_HEADING.to_owned());
    let page = entity::query("content", &json!({ "status": true, "limit": page_size()? }))?;
    let items = page["items"].as_array().cloned().unwrap_or_default();
    let rows = items
        .iter()
        .map(|item| vec![text(item, "title"), text(item, "subtype"), text(item, "updated_at")])
        .collect();
    let links = items
        .iter()
        .map(|item| UiNode::link(text(item, "title"), format!("items/{}", text(item, "id"))))
        .collect();
    let mut document = UiDocument::new(heading.clone())
        .push(UiNode::heading(1, heading))
        .push(UiNode::key_value([
            ("Published items", page["total"].to_string()),
            ("Saves seen", saves()?.to_string()),
        ]))
        .push(UiNode::table(
            vec!["Title".into(), "Subtype".into(), "Updated".into()],
            rows,
        ))
        .push(UiNode::section(Some("Open an item".into()), links));
    // The route permission was checked by the host; this only decides what to show.
    if request.principal.has_permission(CONFIGURE) {
        document = document.push(UiNode::Form(Form::new("settings", "Save heading").field(
            "heading",
            "Page heading",
            Input::Text {
                value: String::new(),
                max_length: Some(80),
            },
        )));
    }
    Response::ui(document)
}

fn item(id: &str) -> Result<Response> {
    // `entity:read` also returns unpublished entities: show only what the page promises.
    let entity = entity::get("content", id)?
        .filter(|entity| entity["status"].as_bool() == Some(true))
        .ok_or_else(|| Error::new(Error::NOT_FOUND, "no such published item"))?;
    Response::ui(
        UiDocument::new(text(&entity, "title"))
            .push(UiNode::key_value([
                ("Title", text(&entity, "title")),
                ("Subtype", text(&entity, "subtype")),
                ("Updated", text(&entity, "updated_at")),
            ]))
            .push(UiNode::link("Back to the digest", "/plugins/digest/")),
    )
}

fn summary() -> Result<Response> {
    Response::json(&json!({ "saves": saves()? }))
}

fn save_settings(request: &Request) -> Result<Response> {
    let heading = parse_heading(&request.form())?;
    kv::set(HEADING_KEY, &heading)?;
    log::info("digest heading changed");
    Response::ui(
        UiDocument::new("Saved")
            .push(UiNode::notice(NoticeLevel::Success, "The heading was saved."))
            .push(UiNode::link("Back to the digest", "/plugins/digest/")),
    )
}

impl Plugin for Digest {
    fn on_hook(&self, hook: &str, mut payload: Value) -> Result<Value> {
        match hook {
            "entity.content.before_save" => {
                let tidy = payload.get("title").and_then(Value::as_str).map(tidy_title);
                if let Some(title) = tidy {
                    payload["title"] = Value::String(title);
                }
                Ok(payload)
            }
            "entity.content.saved" => {
                kv::set_json(SAVES_KEY, &(saves()? + 1))?;
                Ok(payload)
            }
            _ => Ok(payload),
        }
    }

    fn on_request(&self, request: Request) -> Result<Response> {
        let path: Vec<&str> = request.path.split('/').collect();
        match (request.method.as_str(), path.as_slice()) {
            ("GET", [""]) => overview(&request),
            ("GET", ["items", id]) => item(id),
            ("GET", ["summary"]) => summary(),
            ("POST", ["settings"]) => save_settings(&request),
            _ => Ok(Response::not_found()),
        }
    }
}

register_plugin!(Digest);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidies_whitespace() {
        assert_eq!(tidy_title("  Hello \t  world  "), "Hello world");
        assert_eq!(tidy_title(""), "");
    }

    #[test]
    fn heading_is_required_and_bounded() {
        let form = |value: &str| vec![("heading".to_owned(), value.to_owned())];
        assert_eq!(parse_heading(&form(" News ")).expect("valid"), "News");
        assert!(parse_heading(&form("   ")).is_err());
        assert!(parse_heading(&form(&"x".repeat(81))).is_err());
        assert!(parse_heading(&[]).is_err());
    }

    #[test]
    fn the_settings_form_is_a_valid_document() {
        let document = UiDocument::new("t").push(UiNode::Form(Form::new("settings", "Save")));
        assert!(document.validate("/plugins/digest/").is_ok());
    }
}
```

Points to notice:

- The `entity.content.saved` counter is a read-modify-write on `kv`; concurrent saves can lose a
  count. That is acceptable for a statistic, not for money.
- `item` refuses unpublished content even though the capability would return it.
- The settings form is shown only to users holding `plugin.digest.configure`, but the POST
  route is protected by the manifest regardless of what the page shows.
- `parse_heading` returns `Error::invalid`, so a bad heading is shown on the form (422)
  instead of a server error.

## Building

```
rustup target add wasm32-wasip2
cargo build --release --target wasm32-wasip2
```

The output `target/wasm32-wasip2/release/<crate_name>.wasm` (hyphens in the crate name
become underscores) is already a WebAssembly component; no extra tooling is needed. It may
import only the plugin world and WASI preview 2; anything else is rejected at install.

These commands are for code you wrote. **Never run them on a draft written by the
assistant** — see the next section.

### Drafts written by the assistant

Code produced by a model is untrusted input, so an assistant draft is built only inside the
locked-down build container, never on your machine:

```
corlith ai draft --instructions "Log every saved article" --out drafts/save_logger
# review drafts/save_logger, then:
corlith ai build drafts/save_logger            # writes drafts/save_logger.wasm
corlith plugin pack drafts/save_logger --component drafts/save_logger.wasm --out save_logger.tar.gz
```

What a draft may contain is fixed, not negotiated with the model:

- **Files**: `plugin.toml`, `README.md`, `src/**/*.rs`, `tests/**/*.rs` and `assets/**`
  (`.css .csv .html .json .md .svg .txt`) — nothing else, compared case-insensitively. A
  draft can never contain `Cargo.toml`, `Cargo.lock`, a build script (`build.rs` in any
  case), `.cargo/` or a `rust-toolchain` file.
- **Build files are generated.** The model declares dependencies; Corlith writes
  `Cargo.toml` (no build script, no target discovery, `unsafe_code = "forbid"`, its own
  empty workspace) and `Cargo.lock` (exact versions and checksums) itself. Dependencies
  besides the SDK come only from this list, with default features off:

  | Crate | Version | Features allowed | Why it is allowed |
  |---|---|---|---|
  | `base64` | 0.23.1 | `alloc`, `std` | encoding binary data; no dependencies, no build script (`simd-unsafe` is not allowed) |
  | `hex` | 0.4.3 | `alloc`, `std` | digests and ids; no dependencies, no build script |
  | `percent-encoding` | 2.3.2 | `alloc`, `std` | URL encoding for `http:fetch`; no dependencies, no build script |
  | `form_urlencoded` | 1.2.3 | `alloc`, `std` | form bodies and queries; depends only on `percent-encoding` |
  | `itoa` | 1.0.19 | none | fast integer formatting; already in the SDK's tree |

  The SDK re-exports `serde` and `serde_json`. The list lives in
  `corlith_ai::policy::ALLOWED_DEPENDENCIES`; changing it means regenerating
  `crates/corlith-ai/plugin-build/` and rebuilding the image.
- **Sources** are parsed and checked against allow-lists: no `unsafe`, `extern`, `env!` or
  `std::env`, `macro_rules!`, `#[path]`, `#![feature]`, linker or debugger attributes, and
  `include_str!`/`include_bytes!`/`include!` only of files of the draft itself. Every
  attribute, wherever it is written (items, fields, statements, macro inputs, `cfg_attr`),
  must be on a short list and take a fixed form; attribute values are plain literals or
  plain paths, never a macro call such as `#[doc = include_str!(…)]`. In `#[serde(…)]`,
  values serde compiles as code must be a plain path (`with = "codec"`,
  `skip_serializing_if = "Option::is_none"`, `crate = "corlith_plugin_sdk::serde"`) or,
  for `from`/`into`/`try_from`, a plain type (`"Vec<String>"`, no arrays); `bound`,
  `remote` and `borrow` are refused. The exact lists are in
  `crates/corlith-ai/SECURITY.md`.
- **A customisation** of an installed plugin keeps or drops its capabilities but never adds
  one; the draft shows the difference. The original's own Cargo files and build scripts
  never enter the draft.

`corlith ai build` reads the directory as untrusted input (links, files outside the list
and a `Cargo.toml` or `Cargo.lock` that differ from the generated ones are refused), then
builds in a fresh container of the `corlith-workspace` image with no network, a read-only
root, the unprivileged user 10001, every capability dropped, `no-new-privileges`, CPU,
memory, process, file-size and time limits, and a size-limited build directory that is
discarded afterwards. No host directory, socket or environment variable reaches it: the
draft arrives on standard input, and dependencies come only from a read-only registry
snapshot vendored into the image. The component it returns is validated against the plugin
interface before it is written. Rebuild the image (`docker compose --profile tools build
workspace`) after changing the SDK; `corlith ai qualify` reports a stale image.

Before the first build of an image, `corlith ai build` runs the sandbox self-test (the
image's dependency snapshot matches this Corlith; a known-good plugin builds) and pins
the image's id (`sha256:…`); the id is recorded per user, so the test runs once per image.
Builds then start from that id, never from the tag: a tag moved to another image is refused,
and an image that fails the self-test is reported as out of date. `--image-digest
<sha256:…>` (on `ai build` and `ai qualify`) names the id the image was built with
(`docker image inspect --format '{{.Id}}' <image>` after building it): any other image,
whatever its tag, is refused before anything runs (`Sandbox::digest`). Draft builds never use the
`workspace` compose service, which mounts the repository.

Compiler output is untrusted too. The build reports cargo's JSON messages and the files the
compiler read; a build that read a file outside the draft, ran a procedural macro other than
serde's and the SDK's, or ran a build script of the draft is refused and nothing it produced
is used. Only re-rendered errors are shown (file, line, column, error code and a one-line
message, at most 20); messages that could carry text the build read — `compile_error!` and
constant-evaluation failures — are replaced by a fixed text.

The generated `Cargo.toml` names the SDK at `/opt/corlith/sdk`, a path that exists only in
the image, so a plain `cargo build` of a draft on your machine stops before compiling
anything.

## Packaging and signing

The `corlith` CLI handles keys, packages and installation. Commands that touch a site
(`install`, `enable`, `disable`, `uninstall`, `list`) use the site's settings
(`--settings <FILE>`, default `corlith.toml`, overridden by `CORLITH_SECTION__KEY`
environment variables) and its database.

### `corlith plugin keygen --out <DIR> [--keep-existing]`

Writes a new ed25519 key pair into `<DIR>`: `signing.key` (secret, hex; owner-only on
Unix; keep it private and out of version control), `signing.pub` (public, hex) and
`trusted-keys.env` containing `CORLITH_PLUGINS__TRUSTED_KEYS=["<public key>"]`. It
refuses to overwrite an existing pair; with `--keep-existing` it reuses it and prints its
public key.

### `corlith plugin pack <SRC> --out <FILE> [--key <SECRET_KEY_FILE>] [--component <WASM>] [--sbom <FILE>] [--rotation <PREVIOUS_KEY_FILE>] [--published-at <RFC3339>]`

Packs the directory `<SRC>` into a deterministic `.tar.gz`. `<SRC>` provides
`plugin.toml` and optional `assets/`; the component is `<SRC>/plugin.wasm`, or the file
given with `--component` (typically
`target/wasm32-wasip2/release/<crate_name>.wasm`). Other files in `<SRC>` (`Cargo.toml`,
`src/`) are ignored, and any `plugin.sig` in it is dropped. The manifest is validated.
With `--key` the package is signed. Example:

```
corlith plugin pack . --component target/wasm32-wasip2/release/digest.wasm \
  --key ~/keys/signing.key --out dist/digest-0.1.0.tar.gz
```

Package rules (checked again on install, before anything touches the disk): at most 32 MiB
compressed, 512 entries, 32 MiB per file and 64 MiB in total once decompressed; only
`plugin.toml`, `plugin.wasm`, `plugin.sig` at the top level plus `assets/**`; only regular
files and directories (no links); paths at most 200 bytes and 8 levels deep, with
segments of ASCII letters, digits, `.`, `_` and `-` (no hidden names, no trailing dots, no
`..`, no reserved device names such as `con` or `nul`); no duplicates, compared
case-insensitively. Assets are packaged, signed and stored with the installation. The
active version's assets are served at `/plugin-assets/<id>/<version>/<path>` to visitors
who hold the permission of one of the plugin's `GET` routes; only passive types are served
(raster images, fonts, plain text, CSV, JSON, at most 8 MiB each). HTML, SVG, JavaScript,
CSS and unknown types never are, and every response carries `nosniff` and a sandboxing
content security policy.

`--sbom <FILE>` packs a CycloneDX JSON software bill of materials as `sbom.cdx.json`
(instead of one in `<SRC>`); it is validated against the manifest first (its subject must
be this plugin id and version). `--rotation <PREVIOUS_KEY_FILE>` (with `--key`) hands the
plugin over from the key its installed versions are signed with to the `--key` key: it
packs `plugin.rotation`, a statement signed by the previous key naming the new one, so a
site lets this package upgrade those versions without a new review. Without it, a version
signed by another key is staged for review (see below). Every input is checked before
anything is written.

The signature (`plugin.sig`, JSON with `version`, `algorithm` `ed25519`, `public_key`,
`signature` and the publication time) covers SHA-256 digests of the manifest, the
component and every asset (path and content), the SBOM and the **publication time**.
Changing any of them invalidates it.

`--published-at <RFC3339>` sets the publication time the signature carries (for example
`2026-12-13T09:00:00Z`; default: now). Signing writes signature version 3, which covers it:
a site with a minimum release age (`plugins.release_age`, see below) never counts a
release as older than this time, and an attacker cannot alter it without the signing key.
It is the publisher's claim, not a registry's: a holder of a stolen key can sign any time,
including one far in the past, so the site never counts the soak period from earlier than
the moment it first saw the release itself. Only a signed package
carries one (`--published-at` needs `--key`); packages signed before version 3 have none
and are treated as the site's `undated` setting says. `plugin verify` and `plugin review`
print the time.

### `corlith plugin verify <FILE> [--trust <PUBLIC_KEY or @file>]...`

Prints the id, version, name, requested capabilities, signature status and publication
time (`Published:`; "unknown" when the signature carries none), then checks the package
against the site's trust policy plus any `--trust` keys. Fails if the policy would refuse it.

### Soak period for upgrades (`plugins.release_age`)

A stolen publisher key or a compromised publishing pipeline ships a malicious release
within the plugin's existing grants, and a site that upgrades automatically runs it at
once. `[plugins.release_age]` delays that: an upgrade that would activate without review
is staged instead until the release is at least `minimum_hours` old (default **24**).
The age is measured from the **later** of the publication time the publisher's signature
covers (`plugin pack --published-at`) and the moment the release became **eligible** to
activate on its own on this site — no review reason outstanding — by the site's own clock.
That moment (the release's *soak clock*) is recorded in the append-only publisher ledger.
The soak runs only while the release stays eligible: uploading the same package again while
it waits neither restarts nor shortens the wait, but a release that is **rejected**,
refused by the site's install policy, **superseded** by another candidate, or staged for
review for any other reason has its clock reset, and **if it is offered again it soaks the
full period afresh** from that moment. A release that sat staged for review, rejected,
therefore cannot "age" in the meantime and activate at once later. When the site refuses an
upgrade (its install policy, or dependencies the new version would break), the reset is kept
even though the install fails: the kernel commits it with an audit record
`plugin.install_refused` (`PluginManager::install_recorded`, `InstallRefusal`). A backdated signature (a
stolen key signing "published 30 days ago") still waits the full period. A publication time
in the future counts as now. Only a registry's signed attestation for exactly these
contents, from a key in `registry_keys`, is evidence of an earlier release: the period may
then start at the attestation's time — but only for a release whose clock was never reset —
and an `urgent` one skips it. Sites that wait give the publisher, the registry and early
adopters time to notice and revoke the key. It delays; it does not review: anything that
needs an administrator's review stays staged for review whatever this says, and it never
affects a first install. Releases that were waiting when a site upgrades to this behaviour
start their soak clock afresh at the next check.

| Setting | Meaning |
| --- | --- |
| `minimum_hours` | Minimum age of a release to activate on its own; `0` turns the soak period off (at most 8760). |
| `undated` | What a package without a signed publication time gets: `soak_from_arrival` (default: the period runs from when this site first saw it), `review` (it waits for an administrator) or `allow` (no wait). |
| `overrides` | A table of plugin id → hours instead of `minimum_hours` (`0`: no wait for that plugin). |
| `registry_keys` | Hex ed25519 keys of registries whose signed attestation may start the wait at its issue time (an `urgent` one skips it); the publisher's own key never does. |

```toml
[plugins.release_age]
minimum_hours = 48
undated = "review"
registry_keys = ["<64 hex digits>"]

[plugins.release_age.overrides]
my_trusted_plugin = 0
```

The values are checked when settings load. The server's background watch activates a staged
release once it has soaked (re-checked in full as an upgrade, its wait recomputed from the
ledger's soak clock, never from the "soak until" time stored with the candidate;
`PluginManager::promote_soaked`)
and records it as `plugin.promote_soaked` in the audit log; until then the plugins page shows
"waiting to soak until <time>" on the staged update, and an administrator may approve it
earlier. A newly activated version is also on **probation**: if it traps or times out
repeatedly shortly after activating, it is rolled back to the version it replaced
(`PluginManager::enforce_probation`); the failed version is staged for review, the page
shows "rolled back automatically: <reason>" and the audit log records
`plugin.probation_failed`. The rollback takes effect at once; the page and the audit log show
it after the next plugin maintenance run (every `jobs.maintenance_interval_secs`) or the next
plugin change, since listing the plugins never writes.

### Trust policy

Settings `[plugins]` (or `CORLITH_PLUGINS__*`): `trusted_keys` (hex ed25519 public keys of
trusted publishers) and `allow_unsigned` (default `false`). An entry `<hex>@<prefix>`
trusts that key only for the id `<prefix>` and ids continuing it after an underscore
(`…@acme` covers `acme` and `acme_forms`, never `acmecorp_x`; a prefix ending in `_`
covers the ids starting with it); a plain key is trusted for every id. Scoping keys keeps
one publisher's key from being usable for another publisher's ids at all. A malformed
entry (not 64 hex digits, an empty or invalid prefix such as `<hex>@`) trusts nothing,
and the plugin manager refuses to open with one (`InstallPolicy::validate`).

Trust is re-checked whenever anything starts — boot, enable, approve, activate, rollback —
not only at install: removing a key from `trusted_keys` stops what it signed at the next
start (the plugin is held: its restriction hooks deny until an administrator disables or
uninstalls it), and its staged candidates cannot be approved. Revocation is separate and
permanent: `PluginManager::revoke_key` records the key in the append-only publisher ledger
(and `InstallPolicy::revoked_keys` refuses it at install, even with `allow_unsigned`);
everything it signed stops at once and is held, and nothing it signed installs, starts,
is approved or activated again.

**Authenticating the ledger.** The publisher ledger is a single linear hash chain: every
entry records its position and names the entry immediately before it. That detects removed,
rewritten, inserted and reordered entries, and a second copy of any entry, but not a new
entry appended at the end: whoever has the database credentials could append a correctly
chained pin or exemption. Give the plugin manager a ledger key, a secret of at least 32
bytes kept outside the database (`LedgerKey`, `PluginManager::open_authenticated`): every
entry it appends then carries an HMAC-SHA-256 over the chained entry, its position
included, and at start only authenticated entries in their own place are replayed. Without
a key the ledger is unauthenticated (`PluginManager::ledger_authenticated` is `false`; the
manager logs a warning). Ledgers written before entries recorded their position stay
readable: the first append after the upgrade records the switch once (an `upgraded`
entry), and the older entries keep the earlier chaining rule.

**What "ledger tampered" means.** At start the manager reports the publisher ledger as
tampered with when an entry is missing, altered, out of place, a copy of an earlier entry
(for example an old, genuinely signed pin replayed to bring back a retired publisher key),
written in the old format after the upgrade, cut back before the anchored head, or — with a
key — not authenticated. Nothing in such entries is trusted: an old pin replayed at the end
does not become the pin again. Every plugin found needs review and security-critical
plugins are held, with their restrictions denying, until an administrator reviews them. The
ledger itself is append-only and is not repaired; a replayed or forged row stays visible.

**The adoption decision.** A site that adds a key to an existing ledger adopts it once,
explicitly (`adopt_ledger_key_decided`, after `ledger_adoption_needed` says so). Adoption
vouches only for what the head last exported outside the database (`TrustAnchors::ledger_head`)
covers. Every entry beyond that head is *surplus*: it may have been appended by whoever can
write to the database before the key was set. If there is no exported head, every entry is
surplus. `ledger_adoption_surplus` lists the surplus entries with a readable summary of each
("pins publisher key … for plugin `…`"), and nothing is adopted until the administrator names
every one of them, by its hash, as accepted (trusted like the rest) or rejected (kept in the
ledger but never replayed) (`AdoptionDecision`). With nothing beyond the anchored head,
`adopt_ledger_key` adopts without a decision. The authenticated checkpoint records the
decision. A forged adoption checkpoint counts for nothing: it does not block the genuine
adoption and appears among the surplus. The manager never adopts on its own, and adoption is
refused once the ledger has entries written under the key.

| Package | Default policy | `allow_unsigned = true` |
| --- | --- | --- |
| Signed by a trusted key | installed | installed |
| Signed by an unknown key | refused | installed, with a loud warning |
| Unsigned | refused | installed, with a loud warning |
| Signature present but wrong or malformed | refused | refused |

`allow_unsigned` is for development only: settings validation rejects it in production
(`app.environment = "production"`), so a production site cannot be configured to accept
unsigned or untrusted packages.

### `corlith plugin install <FILE>`

Verifies the package against the trust policy, checks that the component compiles and
imports nothing unsupported, unpacks it to `<plugins.dir>/<id>/<version>/` (default
`storage/plugins`) and records it. A new plugin starts disabled with nothing granted. The
command prints the requested capabilities. Administrators can also upload a package on the
admin plugins screen (`/admin/plugins`, permission `plugin.administer`); that upload is
also bounded by the server's request size limit, which the upload form shows.

An upgrade that needs review — it requests more capabilities, declares new hooks, routes,
permissions or required settings, cannot start, or is signed by another key than the one
the site pinned (without a `--rotation` statement) — is **staged** beside the running
version instead of replacing it. The running version keeps working until the update is
approved (`plugin approve`) or discarded (`plugin reject`); `install` then prints the
update's review.

### `corlith plugin review <ID> [--candidate]`

Prints everything the consent screen shows: signature and publisher (with a warning when
the publisher key changed), each requested capability with its description, each hook
with what it allows (and why it would be refused), routes, declared permissions, required
settings, the SBOM summary, deprecation notices, the manifest's SHA-256 digest and the
**consent digest** (SHA-256 over the whole package — manifest, component, assets, SBOM —
and its signer). It ends with the exact `enable` command bound to the consent digest.
`install` prints the same review. With `--candidate` it reviews the update staged beside
the running version, with the reasons it needs review, and ends with the `approve`
command. It also prints the package's publication time and, when the change removes
restrictions the plugin supplied until now (`removed_restrictions`), a line `THIS CHANGE
REMOVES THESE RESTRICTIONS: …` and the matching `--accept-removed` options on the command.

### `corlith plugin approve <ID> <VERSION> (--grant <CAPABILITY>... | --grant-all-requested) --reviewed <SHA256> [--accept-removed <HOOK>]...`, `corlith plugin reject <ID>`

`approve` makes the staged update the active, enabled version with the capabilities
granted here (the same rules as `enable`), bound to the consent digest of
`plugin review --candidate`. If the update removes restrictions from the running version
(`plugin review --candidate` lists them), every one must be named with `--accept-removed`,
item for item: a list that is not exactly the one shown is refused, and the audit record
(`plugin.approve`) names the removed restrictions. If it cannot start, the running version keeps running and the
update stays staged. `reject` discards the staged update; the running version is
unchanged. On the admin screen a staged update is shown on its plugin's card, with
"Review update" (the consent dialog) and "Discard update".

### `corlith plugin enable <ID> (--grant <CAPABILITY>... | --grant-all-requested) --reviewed <SHA256> [--accept-removed <HOOK>]...`

Grants capabilities and starts the plugin. `--reviewed` is required: it is the consent
digest shown by `plugin review` (or after `install`), and enabling is refused if the
installed package or its signer no longer match it (for example because a new version was
installed after you reviewed it). When enabling removes restrictions that the plugin's recent
versions supplied (`plugin review` lists them), they must be named with `--accept-removed`,
item for item. The grant must equal the requested set: granting
something not requested is refused, and so is leaving out anything requested (the plugin
cannot start without all of them). `--grant` is repeatable; `--grant-all-requested`
grants exactly what the manifest requests. On the admin screen the same happens through a
consent dialog listing each capability, hook, route and permission with its description,
and the dialog submits the consent digest of what it showed. Enabling registers the plugin's hooks
and permissions; it fails if a route names a core permission that does not exist, or if a
hook is not allowed by the hook policy (see [Hooks and capabilities](#hooks-and-capabilities)).

### `corlith plugin versions <ID>`, `corlith plugin activate <ID> <VERSION>`, `corlith plugin rollback <ID>`

`versions` lists every installed version of a plugin, marking the active one and the
rollback target, and a staged update. `activate` makes an installed version the active one; `rollback` returns
to the version that was active before. A version that needs review (see below) stays off
until it is enabled again with `--reviewed`.

### `corlith plugin disable <ID> [--confirm-restriction <ITEM>]... [--confirm-version <VERSION> --confirm-digest <SHA256>]`, `corlith plugin uninstall <ID> [...]`, `corlith plugin list`

`disable` stops the plugin and removes its hooks and permissions; the grant is kept. For a
security-critical plugin both commands are refused unless every restriction removing it
takes away is named with `--confirm-restriction` (once per item; `list` prints them on the
plugin's `security-critical:` line, and a held plugin on a `held — still denying:` line)
**and** the confirmation is bound to what `list` shows on the next line: the version
(`--confirm-version`) and its consent digest (`--confirm-digest`; the package contents and
signer). A confirmation shown for one version is refused once the plugin has been upgraded
(`PluginManager::disable_confirmed` / `uninstall_confirmed`).
`uninstall` disables it, forgets it and deletes all its installed versions.
Uninstalling (from the admin screen or the CLI) also deletes the plugin's key/value data,
its configuration subtree and every role's grants of its permissions. `list` prints each plugin's id, version, status
(`enabled`, `disabled` or `needs review`), granted capabilities and signature status, and
a staged update with the reasons it needs review.

A running server notices plugin state changes made out of process (for example by these
CLI commands) within a few seconds, without a restart.

### `corlith plugin recover <ID> --version <VERSION> --contents <SHA256> [--accept-removed <HOOK>]... --reason <TEXT>`

Recovery after a bad release whose signer was then revoked. `plugin list` prints, under a
held plugin whose signer is revoked, each recoverable installed version on a `recoverable:`
line with its recorded contents digest, its restrictions and the restrictions running it
would remove. `recover` runs the named version again despite its revoked signer
(`PluginManager::recover_version`): `--contents` must be the recorded digest and
`--accept-removed` exactly the restrictions that would be removed (none when it has them
all). The decision is an exemption for exactly those contents; nothing else the key signed
runs. It goes through the authority gate and is audited as `plugin.recover` with the
returned record (version, contents digest, signer, what it overrides, the version replaced,
the removed restrictions and `--reason`). On the plugins page an administrator does the
same with their password re-entered ("Recover an earlier version" on the held plugin).

The plugin manager enforces the preconditions itself, whatever calls it: recovery is refused
(conflict) unless the plugin is held and the signer of its active version is revoked or no
longer trusted; otherwise running another version is an activation, which stages what an
administrator must see. `PluginManager::recoverable_versions` lists the versions and what
each removes from the same computation the decision makes, so what is shown is what is
required.

### `corlith plugin ledger-key generate`

This command is for site operators, not package authors. It prints a new random publisher
ledger key (32 random bytes as 64 hexadecimal digits) and nothing else is done with it: the
key is not stored, logged or written to the database.

Put the printed value in the settings file as `plugins.ledger_key`, or in the environment as
`CORLITH_PLUGINS__LEDGER_KEY`, and keep it out of the database and out of backups of the
database. The publisher ledger records which signing key is pinned for each package, which
keys are revoked, and when a release was first seen. Without a key the ledger is only as
trustworthy as the database: anyone able to write to it could add a pin for their own key.
With a key, every ledger entry carries a keyed signature, and an entry that was written
straight into the database is not trusted.

The first start with a key adopts the existing ledger once, through the authority gate and
with an audit record. While no key is set, the plugins page and `corlith plugin list` show a
warning that the ledger is not authenticated. If the ledger is ever reported as tampered,
installed packages are held for review rather than trusted; see [running from source and configuration notes](../guide/from-source.md) for the recovery
steps. Losing the key has the same effect, so store it as carefully as a signing key.

### `corlith plugin ledger-adopt [--accept <ENTRY_HASH>]... [--reject <ENTRY_HASH>]...`

For site operators. The first start with a `plugins.ledger_key` adopts the existing publisher
ledger automatically only when it is exactly the head last exported to `.ledger-head` in the
plugin directory (outside the database). Entries beyond that head may have been appended by
whoever can write to the database, so they are never adopted on their own: the application
starts, logs a warning, shows it on the dashboard, `/healthz`, the plugins page and
`corlith plugin list`, and the plugins whose publisher facts depend on the ledger stay held (their
restrictions keep denying).

`corlith plugin ledger-adopt` with no option lists those entries, each with its hash and a
one-line description of what it records. To adopt, give a decision on every one of them:
`--accept <hash>` vouches for it like the anchored entries, `--reject <hash>` leaves it in the
ledger (which is append-only) but never trusts it. Anything less than a decision on each entry
is refused and nothing is adopted. The adoption runs through the authority gate as the
operator and is audited as `plugin.ledger_key.adopt` with the accepted and rejected hashes.
While the adoption waits, nothing is appended to the ledger (an entry written under the key
would make the adoption impossible) and the ledger head is not exported again (that would
anchor the entries beyond it): a key revocation still applies at once and reaches the ledger
after the adoption; changes that record publisher facts (installing, approving, recovering,
a soak clock) are refused until then. Nothing records the plugins as suspended either: once
adopted, the plugins held while it waited run again as they were (one whose publisher facts
only a rejected entry recorded stays held for review); running servers pick the change up
within a few seconds.

### `corlith plugin keys`, `corlith plugin revoke-key <HEX> --reason <TEXT>`

`keys` lists the publisher keys: every key `plugins.trusted_keys` trusts (with its id scope)
and every revoked one (with the reason). `revoke-key` revokes a key for good, through the
authority gate (recorded in the audit log as `plugin.key_revoked`, by the operator): every
plugin it signed stops at once — security-critical ones are held, their restrictions still
denying, until disabled or uninstalled — and nothing it signed installs, starts, is
approved or activated again, whatever `trusted_keys` says. The revocation is kept in the
append-only publisher ledger. On the plugins page an administrator does the same with
their password re-entered.

A held plugin's denying stubs answer what its active version *and its retained (recently
active) versions* restricted (`PluginRecord::stub_restrictions`), so revoking a key after a
release that restricted less still denies what the plugin used to restrict. Recovering
from a bad release has three explicit paths:

1. keep the plugin held (it keeps denying);
2. re-activate a specific earlier version despite its revoked signer with
   `PluginManager::recover_version` (`RecoveryDecision`: the version, its recorded contents
   digest from `versions` (`InstalledVersion::contents_sha256`), exactly the restrictions it
   would remove, and the reason). The decision is an exemption for exactly those contents,
   kept in the ledger; the returned `RecoveryRecord` is what the kernel audits. Nothing
   else the key signed runs, installs or is approved;
3. disable or uninstall it with an itemised, digest-bound confirmation:
   `PluginManager::disable_confirmation` shows the version, consent digest and the
   restrictions that go; `disable_confirmed` / `uninstall_confirmed` refuse anything else
   (a confirmation shown for another version or other contents never disables what runs
   now).

### Upgrades and review

Install the new package like a new one. The new `version` must be strictly higher than
every installed version. Previous versions stay on disk beside it. **Nothing replaces the
running version before the new one has been started:** every version change is prepared
completely (files verified, component compiled, grant, hooks and permissions checked) and
then swapped in atomically, so hooks are never absent and never served by two versions.

- An upgrade that changes nothing an administrator must see becomes the active version at
  once and keeps its status; the grant keeps only capabilities that are still requested.
- An upgrade that requests a capability that was not granted, declares a new hook, a new
  or changed route or permission, or a new `required` setting without a default, cannot be
  started, or is signed by another key than the one pinned for the id, is **staged**: kept
  beside the running version, which keeps running with its hooks and grant. Nothing about
  the active version or the version history changes until an administrator approves it
  (`PluginManager::approve`, with the grant and the candidate's consent digest) or rejects
  it (`PluginManager::reject`: the candidate is deleted without a trace). The listing shows
  the candidate with its reasons (`candidate`), and `review_candidate` shows its consent
  screen.
- A candidate signed by another key inherits nothing; it cannot displace a candidate from
  the pinned publisher, and it never blocks the pinned publisher's next release (staged
  versions are not compared against). Approving it pins its key. A publisher moving to a
  new key ships a rotation statement signed by the pinned key (`plugin.rotation`, see
  [supply-chain.md](supply-chain.md)); with it the upgrade is treated like any other.
- **The restriction set never shrinks without review** (`corlith_plugin::restriction`).
  A plugin's restrictions are its hooks that fail closed when it is absent, with the
  authority to influence them (hook × scope × delivery strength given the grant). For a
  plugin that is meant to be enabled, a version change that removes one — the hook is
  gone, its scope narrowed (`entity.content.access` → `entity.content.article.access`),
  or it became observe-only because `entity:write:<type>` is no longer granted — or that
  drops the manifest's `security_critical` declaration is a review reason in **every**
  install-gate mode and is never activated automatically. The review lists exactly which
  restrictions would be removed (`PluginReview::removed_restrictions`,
  `CandidateSummary::removed_restrictions`, one reason each). The same rule applies to
  installs, activations, rollbacks and recoveries; an approval is refused if activating
  the candidate would by then remove more than its review listed. An upgrade is
  security-critical (for the install gate) if the old *or* the new version is.
- **What a disabled plugin last enforced counts.** Disabling records what the plugin
  restricted while it ran (`PluginRecord::last_enforced`); however many versions are
  installed while it is disabled, and whatever retention drops, enabling it — or approving a
  candidate of it — lists every one of those restrictions the version to run lacks, and
  uninstalling it must confirm them. Running it again clears the record.
- **Structure changes made while a plugin does not run.** Renaming or deleting a subtype,
  and deleting a field, are refused while a plugin restricting that subtype runs (type-level
  `entity.<type>.<event>` hooks, which receive every subtype and may branch on its name or
  fields, or hooks scoped to the subtype by name). For an installed plugin that does not run —
  disabled, awaiting review, or a staged candidate — the change goes ahead with a warning and
  is recorded against it (`PluginManager::note_structure_change`,
  `PluginRecord::structure_notes`): its review lists the change among what enabling or
  approving removes, so it is acknowledged item for item, with the same authority as removing
  a restriction. Running it again clears the notes.
- Activating or rolling back to a retained version that needs review (a grant that is not
  current, a wider surface, fewer restrictions, another key) stages it the same way.
- **Probation.** A start probe cannot prove good behaviour, so a newly activated version
  (an upgrade, approval, activation or rollback that replaced a running version) runs on
  probation for `Limits::probation` (10 minutes). If it traps or times out
  `Limits::probation_faults` (3) times in that window, the version it replaced is swapped
  back in at once — when that one restricts at least as much — and the failed version is
  staged for review with the reason (`PluginManager::enforce_probation`, which runs before
  every lifecycle operation and listing, returns the `ProbationEvent`s to report). Calls
  that fail meanwhile are answered as the failure table says (deny/veto), so restrictions
  never lapse. If the replaced version restricts less, nothing is restored: the plugin is
  held, its restrictions denying, until an administrator decides.
- **Minimum release age (staged rollout).** `InstallPolicy::release_age`
  (`ReleaseAgePolicy`) holds an upgrade that would activate automatically as a staged
  candidate until the release is at least `minimum` old, measured from the publication
  time the publisher's signature covers (`Package::sign_published`, signature version 3;
  versions 1 and 2 stay valid). Releases without one follow `undated`
  (`soak_from_arrival`, the default; `review`; `allow`). `overrides` sets a per-plugin age.
  A candidate that only waits for its age is activated by `PluginManager::promote_soaked`
  (the kernel calls it periodically), re-checked in full. Only a registry attestation
  (`plugin.attestation`, `ReleaseAttestation`: id, version, contents digest, `urgent`,
  issue time, signed by a key in `registry_keys`, never the publisher's) marks an urgent
  security release that skips the wait. This gives the publisher and early adopters time to
  notice a stolen key or a malicious release and revoke it before it reaches a waiting
  site; it does **not** stop a patient attacker who waits out the soak period, a
  malicious release nobody notices, or a key holder who backdates the publication time.
- Publisher pins live in an append-only ledger: an uninstall does not forget them, so
  reinstalling an id under another key needs review too. A state store may keep the ledger
  apart from the state (`PluginStateStore::ledger` / `append_ledger`; the file store
  writes `<state>.ledger`, the kernel an insert-only `plugin_ledger` table), so deleting
  the state does not reset a pin; an empty ledger while plugin files or records exist is
  treated as tampering (everything found needs review; enabled plugins are held). Once a
  ledger exists, nothing but revocations is ever imported from the mutable state row: a
  pin, binding or exemption only the state row has is tampering for that plugin id. Every
  ledger entry records its position (`seq`) and names the hash of the entry right before it
  (`prev`): the ledger is one linear chain, and a fork, an entry out of place or a copy of
  an earlier entry is tampering, so a store shared by several instances must serialize
  appends (the kernel appends under its authority gate's lock). The chain is verified at
  open (`verify_ledger`), and
  `PluginManager::ledger_head` exports a head (`LedgerHead`: entry count and running
  digest) the kernel anchors in the settings and passes back through
  `PluginManager::open_anchored` (`TrustAnchors::ledger_head`): a ledger that no longer
  begins with the anchored entries is tampering. Revocations survive an emptied ledger:
  `TrustAnchors::revoked_keys` (mirrored by the kernel into the settings) is unioned with
  the ledger's and the state row's.
- A dependent never blocks an upgrade of its dependency: when the new active version
  leaves an enabled dependent's range (`=1.0.0`, say), the dependent (and whatever depends
  on it) is stopped with status `needs_review`, the reason in `review_reasons`, and *held*:
  its restriction hooks deny until an administrator enables it again (once a version in
  range is active), disables or uninstalls it. An upgrade that would suspend an enabled
  dependent of **another publisher** is staged for review instead of activated: one
  publisher's routine release never takes another publisher's plugin down.
- Every version is *probed* before it is swapped in (install, enable, approve, activate,
  boot): it is instantiated and answers a harmless call (`plugin.probe`, no capabilities)
  within the normal limits. A version that cannot be instantiated or traps is never
  activated; an upgrade that fails the probe is staged with the reason.
- The site's install policy may stage or refuse what would otherwise auto-activate:
  `InstallPolicy::gate` (an `InstallGate`) decides `auto`, `stage` or `refuse` per package
  from its review data (`InstallReview`: security-critical or not, publisher and pinned
  publisher, added capabilities, reasons, dependents it would suspend). The kernel sets it
  from `plugins.install_gate`: `stage_security_critical` (the default) stages every upgrade
  of a security-critical plugin for approval — the running version keeps running until an
  administrator approves the update — and activates other upgrades at once; `auto`
  activates every upgrade at once; `stage_all` stages every upgrade.
- Staging is bounded: at most `Limits::max_staged_per_publisher` (4) candidates per
  signing key (more are refused) and `Limits::max_staged_candidates` (16) per site (the
  oldest upload is evicted); compiling packages of a key that is not pinned for the id is
  limited to 12 per key and hour. Staging never adds manifest bindings.

Consent is bound to exactly what was reviewed: `consent_sha256` (shown with the review)
covers the id, version, everything the package signature covers (manifest, component,
assets, SBOM) and the signing key. `enable_reviewed` and `corlith plugin enable
--reviewed` accept it; a manifest digest alone is deprecated (logged) and still accepted
only while that manifest was only ever installed with these exact contents and this
signer (an `ambiguous` mark is never evicted).

Before loading, the host checks the installed files against the digests recorded at
install, so files modified on disk afterwards are not loaded.

## Sandbox limits

Per call (a hook invocation or a request):

| Limit | Default | Setting |
| --- | --- | --- |
| Fuel (roughly instructions) | 500,000,000 | `plugins.fuel_per_call` |
| Linear memory (the sum over all of the component's memories) | 64 MiB | `plugins.max_memory_bytes` |
| Wall-clock deadline, including time waiting on host calls | 2,000 ms | `plugins.call_timeout_ms` |
| Host calls | 1,000 | fixed |
| Hook payload/result, request/response body | 1 MiB each | fixed |
| Wasm stack | 512 KiB | fixed |
| Instances / tables / memories | 32 / 32 / 4 | fixed |
| Table elements (the sum over all tables) | 100,000 | fixed |
| Live WASI resources | 1,000 | fixed |

Exceeding a limit aborts the call; the cause (`out of fuel`, `deadline exceeded`,
`memory limit`, `host call limit`, `trap`) is logged. A panic in the plugin is a trap.
Other plugins and requests are unaffected.

Across calls: at most 8 calls of one plugin run at once with 32 more waiting, and 64 calls
of all plugins with 256 waiting; beyond that a call fails at once with `busy`. After 5
sandbox faults in a row a plugin is suspended for 30 seconds (its calls fail at once with
`suspended`, and the listing shows it), then one trial call decides whether it resumes.

## Testing a plugin

1. **Unit-test pure logic natively.** Keep parsing, validation and formatting in plain
   functions and test them with `cargo test` on your normal host target, as in the worked
   example. The crate compiles natively, but host functions (`kv`, `entity`, `log`, ...)
   only work inside the sandbox, so do not call them from native tests. `UiDocument`
   building and `document.validate(mount)` work natively.
2. **Build the component** with `cargo build --release --target wasm32-wasip2`.
3. **Check the package** with `corlith plugin pack ...` (validates the manifest) and
   `corlith plugin verify <FILE> --trust @<dir>/signing.pub`.
4. **Install in a development site.** Generate a dev key with `plugin keygen`, trust it
   (`CORLITH_PLUGINS__TRUSTED_KEYS`, see `trusted-keys.env`) or, on a development site
   only, set `plugins.allow_unsigned = true`. Then `corlith plugin install`,
   `corlith plugin review <id>`, `corlith plugin enable <id> --grant-all-requested
   --reviewed <sha256>` (the digest the review printed), grant the plugin's permissions to a
   role, and open `/plugins/<id>/`. Bump `version` for every reinstall. Watch the server log
   for capability denials and limit errors.

How the framework tests itself with example plugins: `examples/plugins` is a separate
Cargo workspace with `hello` (the reference plugin: `page.props` filter, a UI page with a
visit counter and a form) and `hostile` (a deliberately malicious test fixture whose hooks
attempt infinite loops, unbounded allocation, deep recursion, import spam, sleeping, WASI
file/environment/network access, oversized payloads, key/value escapes, forbidden fetches
and bad responses; never install it on a real site). The integration tests in
`crates/corlith-plugin/tests` (`sandbox.rs`, `lifecycle.rs`) build both guests once with
`cargo build --release --target wasm32-wasip2`, package them in memory (often with a
manifest of their own), install them into a `PluginManager` backed by the in-memory
`corlith_plugin::testing::MemoryHost`, and assert that every attack fails fast and cleanly
and that install, enable, upgrade review and tamper detection behave as described here.
`cargo xtask plugins` builds the example guests, and `cargo xtask package-plugins` also
packages `hello` as `target/plugins/hello.tar.gz`, signed with a development key kept in
`target/plugins/dev-key/`, using the CLI commands above.

## Security do's and don'ts

Do:

- Request the minimum: one entity type rather than several, one exact host per
  `http:fetch:<host>`, no `entity:write:<type>` if you only read.
- Protect every route with the narrowest permission; declare your own `plugin.<id>.*`
  permissions and mark dangerous ones `restricted = true`.
- Treat everything from requests, hook payloads, entities and fetched responses as
  untrusted input; validate it and return `Error::invalid` with a helpful message.
- Remember that `entity:read:<type>` returns unpublished entities and bypasses access
  rules: decide explicitly what each visitor may see.
- Keep hook handlers, especially `before_save` handlers, small and fast; a failure there blocks
  saves.
- Subscribe per entity type, and only to the types you need: each needs its
  `entity:read:<type>`.
- Bound what you store and list in `kv`, and expect lost updates under concurrency.
- Use relative links (`items/42`) in UI documents.

Don't:

- Don't ask for capabilities "just in case": every one is shown to the administrator, and
  all must be granted for the plugin to start.
- Don't put secrets in `plugin.toml`, assets or the component; they are readable by anyone
  who has the package.
- Don't rely on assets of any other type than images, fonts, plain text, CSV or JSON:
  only those are served (at `/plugin-assets/<id>/<version>/<path>`, once the kernel mounts
  it), never HTML, SVG, scripts or styles.
- Don't rely on headers, cookies or sessions: the plugin only gets the allow-listed headers
  and the `Principal`.
- Don't try to return HTML, SVG, scripts, redirects or cookies; the host refuses them.
- Don't log personal data or tokens; logs are read by operators.
- Don't depend on state between calls in memory or statics; use `kv`.
- Don't commit `signing.key`; anyone holding it can publish updates your users trust.
