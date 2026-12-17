# Plugin manifest reference (`plugin.toml`)

`plugin.toml` is the complete, static registration of a plugin. Every hook it handles,
every route it answers, every permission it declares and every capability it may use is
listed here, so an administrator can review all of it before any plugin code runs. A
plugin cannot register anything at runtime that its manifest does not declare.

The host parses the manifest with `Manifest::parse` (`crates/corlith-plugin/src/manifest.rs`)
when a package is packed, verified and installed.

## General rules

- The file must be UTF-8 and at most 64 KiB (65,536 bytes).
- Parsing is strict: an unknown key at any level (top level, inside `[[hooks]]`,
  `[[routes]]`, `[[permissions]]` or a `[config.<key>]` table) is an error.
- All problems found by validation are reported together.
- Text fields (`name`, `description`, `author`, `license`, permission `title` and
  `description`, config `title` and `description`) must not contain control characters
  (including newlines and tabs) or bidirectional-override characters (U+202A–U+202E,
  U+2066–U+2069). This keeps the consent screen from being spoofed.
- Lengths are measured in bytes. "Short text" means at most 200 bytes; "long text" means
  at most 2,000 bytes.
- Each list (`capabilities`, `hooks`, `routes`, `permissions`) and the `config` table hold
  at most 64 entries.

An *identifier* is a lowercase ASCII letter followed by lowercase letters, digits or `_`,
at most 64 characters (for example `reading_list`). A *permission-style id* is one or more
`.`-separated segments of lowercase letters, digits and `_`, no empty segment, at most 128
bytes in total (for example `plugin.reading_list.view` or `page.props`).

## Top-level keys

| Key | Type | Required | Default | Rules |
| --- | --- | --- | --- | --- |
| `id` | string | yes | – | Identifier of at most 57 characters. Unique per site. |
| `name` | string | yes | – | Short text, not blank. |
| `version` | string | yes | – | Full semantic version: `1.2.3`, optionally with pre-release/build (`1.0.0-beta.1`). `1.2` is refused. |
| `description` | string | no | `""` | Long text. |
| `author` | string | no | `""` | Short text. |
| `license` | string | no | `""` | Short text, e.g. an SPDX expression. |
| `api_version` | string | yes | – | A plugin interface version the host supports: currently `"0.2"` or `"0.1"`. |
| `capabilities` | array of strings | no | `[]` | Each a valid capability (see below), no duplicates, at most 64. |
| `hooks` | array of tables | no | `[]` | `[[hooks]]` entries, at most 64. |
| `routes` | array of tables | no | `[]` | `[[routes]]` entries, at most 64. |
| `permissions` | array of tables | no | `[]` | `[[permissions]]` entries, at most 64. |
| `config` | table of tables | no | `{}` | `[config.<key>]` entries, at most 64. |
| `dependencies` | table of strings | no | `{}` | Other packages this one needs, by id, each with a semver range: `dependencies = { other = "^1.2" }`. At most 32; a package cannot depend on itself. It enables only while every dependency is installed, enabled and in range. A dependency grants no authority: packages still talk to each other only through hooks. |
| `kind` | string | no | `"plugin"` | `"plugin"` or `"theme"`. A theme package has no `plugin.wasm`, a `[theme]` section, and none of `capabilities`, `hooks`, `routes`, `permissions`, `config`, `dependencies` or `security_critical` (all refused). Its `[theme]` section and files are described in [`docs/themes/authoring.md`](../themes/authoring.md). One id is one kind for ever. |
| `catalogues` | table of strings | no | `{}` | Interface catalogues by language (see [`[catalogues]`](#catalogues)), in plugins and themes. |
| `theme` | table | for a theme | – | The `[theme]` section of a theme package (stylesheets, zones, arrangements, fonts, tokens, options). Refused in a plugin. |
| `security_critical` | boolean | no | `false` | Declares the plugin security-critical. A plugin subscribing to `collect`, `veto` or `alter` entity hooks (`access`, `restrict_query`, `validate`, `before_delete`, `before_save`, `load`, `normalize_field`) with `entity:write:<type>` is security-critical anyway (no opt-out). While a security-critical plugin is meant to be enabled but not running, its restriction hooks deny in its place; the review warns that disabling it removes its restrictions, and an install policy may stage its upgrades. |

A plugin may offer **pieces** for the theme zones by declaring the hook `<id>.piece` (its own
namespace) and answering it with exactly `{ "items": [{ "text": "…", "href": "/path" }] }`: at
most 20 items, plain text (no `<`, control or bidirectional-override characters), addresses that
are paths of the site or `https://` URLs. The payload is `{ "name": <the piece's name>, "page":
{ "kind", "path", "language" } }` (the page's path without a language's URL prefix, and the
page's language code; never the visitor). Any other reply leaves the piece out.

### `id`

The id is also the plugin's namespace everywhere:

| Derived from `id` | Value |
| --- | --- |
| Route mount | `/plugins/<id>/` |
| Permission prefix | `plugin.<id>.` |
| Key/value namespace (`kv`) | `plugin_<id>` |
| Configuration subtree (`config:read`) | `plugin.<id>.<key>` |
| Provider name on the hook bus and permission registry | `plugin:<id>` |
| Install directory | `<plugins.dir>/<id>/<version>/` |

Ids are at most 57 characters so that every derived name fits: the key/value namespace
`plugin_<id>` is then always an identifier of at most 64 characters, and distinct ids
never share a namespace (`corlith_plugin::manifest::kv_namespace`). Hosts reserve the
`plugin_` prefix for plugins.

### `version`

Upgrades must have a strictly higher `version` than the installed one; installing the same
or a lower version is refused. See "Upgrades" in [authoring.md](authoring.md).

### `capabilities`

Capabilities are strings in a fixed grammar. Anything else is refused.

| Capability | Grants |
| --- | --- |
| `log` | Write messages to the site log. |
| `kv` | Read and write the plugin's own key/value namespace. |
| `entity:read:<type>` | Read (get and query) every entity of entity type `<type>`, including unpublished ones. |
| `entity:write:<type>` | Create, update and delete entities of entity type `<type>`. Does not include get or query (a save returns the saved entity). |
| `config:read` | Read the plugin's own configuration subtree. |
| `http:fetch:<host>` | Outbound HTTPS requests to exactly this host name. |
| `visitor:read` | Who the visitor is: account id and roles in the access, listing and deletion hooks the plugin subscribes to, and the visitor's `menu` in `page.props`. Without it those hooks carry only whether the visitor is signed in and which permissions on that entity type they hold. |

- `<type>` is an identifier (for example `content`). There are no wildcards:
  `entity:read:*` is refused.
- `<host>` is a lowercase, fully qualified DNS name (it must contain a dot), 1–253
  characters, made of labels of `a-z`, `0-9` and `-` (no label starts or ends with `-`,
  labels at most 63 characters). Refused: IP literals (`127.0.0.1`, `[::1]`,
  `2130706433`), wildcards (`*.example.com`), ports (`example.com:443`), user info
  (`user@example.com`), uppercase letters, a trailing dot, an all-numeric last label, and
  the suffixes `localhost`, `local`, `internal` and `localdomain`.
- Matching is exact: `http:fetch:api.example.com` does not allow `example.com` or
  `eu.api.example.com`. List each host separately.
- `log:extra`, `kv:other_plugin`, `config:write`, `entity:admin:content` and similar
  variations are refused.

Every requested capability must be granted for the plugin to start; there is no partial
grant. See [authoring.md](authoring.md) for exactly what each one allows.

## `[[hooks]]`

One table per hook the plugin handles.

| Key | Type | Required | Default | Rules |
| --- | --- | --- | --- | --- |
| `name` | string | yes | – | Permission-style id (for example `page.props`). Each hook at most once. Must be a hook available to plugins and covered by `capabilities` (see below). |
| `priority` | integer | no | `0` | Within `-1000..=1000`. Lower runs first; equal priorities run in registration order. |

### Hooks and capabilities

Every hook has a class that says what its payload carries; installing the package fails
unless each listed hook is available to plugins and the manifest requests what it needs:

| Hook | Needs | The reply counts with |
| --- | --- | --- |
| `entity.<type>.<event>`, `entity.<type>.<subtype>.<event>`, `entity.<type>.<subtype>.<field>.normalize_field`, `subtype.<type>[.<subtype>].<event>`, `field.<type>[.<subtype>].<event>` | `entity:read:<type>` | `entity:write:<type>` (otherwise the plugin only observes) |
| `page.props` | nothing (the visitor's `auth`, `flash`, `errors` and `old` are removed; replies may only add keys) | – |
| `<id>.<anything>` (the plugin's own namespace, not a core one) | nothing | – |
| broad forms (`entity.<event>`, `subtype.<event>`, `field.<event>`, `field_type.<type>.normalize_field`) and any hook no module classified | refused | – |

The events and payloads are described in [authoring.md](authoring.md) ("Hooks and
capabilities").

## `[[routes]]`

One table per HTTP route. Routes are mounted under `/plugins/<id>/`.

| Key | Type | Required | Default | Rules |
| --- | --- | --- | --- | --- |
| `method` | string | yes | – | One of `GET`, `POST`, `PUT`, `PATCH`, `DELETE` (upper case). |
| `path` | string | yes | – | Relative path, see below. Each (`method`, `path`) pair at most once. |
| `permission` | string | yes | – | Permission the visitor needs. Not empty; see below. |

### Route `path`

- `""` is the mount itself (`/plugins/<id>/`).
- Otherwise `/`-separated segments with no leading or trailing `/`, at most 8 segments and
  200 bytes.
- A segment is either a literal of `a-z`, `0-9`, `_` and `-` (for example `items`,
  `read-state`), or a placeholder `{name}` where `name` is an identifier (for example
  `{item}`).
- Nothing else is representable: no `..`, `.`, empty segments, uppercase, `%`, `?`, `\`
  or dots inside literals.

Three kinds of route therefore exist: the mount (`path = ""`), a literal path
(`path = "export"`, `path = "items/new"`) and a path with placeholders
(`path = "items/{item}/read-state"`).

Matching: the request path (relative to the mount) must have the same number of segments
as the route path; literal segments must be equal, and a placeholder matches any value of
1–128 characters made of ASCII letters, digits, `-`, `_`, `.` and `~`, except `.` and
`..`. The first matching route in manifest order wins, so list `items/new` before
`items/{item}`. The plugin receives the concrete path (for example `items/42`) and parses
placeholders itself. A trailing slash makes an extra empty segment, so `items/42/` does
not match `items/{item}`.

### Route `permission`

- Must be a valid permission-style id.
- If it starts with `plugin.`, it must be one of the permissions this manifest declares in
  `[[permissions]]`. (So a route can never use another plugin's permission, nor the core
  `plugin.administer` permission.)
- Otherwise it names a core permission (for example `admin.access` or `user.view`). It is
  checked when the plugin is enabled: if no such permission is registered the plugin does
  not start.

The host checks the permission before calling the plugin. An anonymous visitor without it
gets an "unauthenticated" error (401); a logged-in visitor without it gets "access denied"
(403). Administrators hold every permission.

## `[[permissions]]`

Permissions the plugin declares. They appear on the site's permissions screen, where
administrators grant them to roles. They exist only while the plugin is enabled.

| Key | Type | Required | Default | Rules |
| --- | --- | --- | --- | --- |
| `id` | string | yes | – | Must start with `plugin.<id>.` and be a valid permission-style id, e.g. `plugin.reading_list.view`. Unique. |
| `title` | string | yes | – | Short text, not blank. |
| `description` | string | no | `""` | Long text. |
| `restricted` | boolean | no | `false` | `true` flags the permission as security-sensitive in the admin UI. |

`plugin.<id>` alone is not a valid permission id (it lacks the final segment), and the
prefix must match exactly: for plugin `hello`, `plugin.hellox.view` is refused.

## `[config.<key>]`

An optional schema for the plugin's configuration subtree. `<key>` is an identifier.

| Key | Type | Required | Default | Rules |
| --- | --- | --- | --- | --- |
| `type` | string | yes | – | `string`, `integer`, `number` or `boolean`. |
| `title` | string | yes | – | Short text, not blank. |
| `description` | string | no | `""` | Long text. |
| `required` | boolean | no | `false` | Without a `default`, the plugin cannot be enabled until a valid value is stored. |
| `default` | any TOML value | no | none | Must match `type` (see below). |

Type matching for `default`:

| `type` | Accepted `default` |
| --- | --- |
| `string` | a TOML string |
| `integer` | a TOML integer (`5`; `5.0` is refused) |
| `number` | a TOML integer or float (`5`, `0.5`) |
| `boolean` | `true` or `false` |

What the host does with the schema (`corlith_plugin::config`):

- `config::get("<key>")` returns the value stored in the configuration document
  `plugin.<id>.<key>` if it has the declared `type`, otherwise the `default`, otherwise
  `None`. A stored value of the wrong type is never handed to the plugin (it is logged).
- Keys the schema does not declare return `None` and never reach the configuration store.
- A `required` key without a `default` must have a valid stored value before the plugin
  can be enabled; an upgrade that adds such a key needs review.
- Hosts validate a value before storing it with `Manifest::check_config_value`, and show
  effective values with `PluginManager::config`.

A manifest without any `[config]` table keeps the schemaless behaviour: `config::get`
returns whatever is stored under the key.

## `[catalogues]`

Interface catalogues by language: `fr = "locales/fr.ftl"` maps a lower-case language code (at
most 12 characters of letters, digits and `-`) to the path of a `.ftl` file among the
package's assets (relative to `assets/`; letters, digits, `/`, `.`, `_` and `-`, no empty,
`.` or `..` segment, at most 256 bytes). At most 32 catalogues. Each file must exist and pass
the catalogue checks when the package is read (see the authoring guide, "Translating a
package"); otherwise the package is refused.

## Minimal manifest

```
id = "minimal"
name = "Minimal"
version = "0.1.0"
api_version = "0.1"
```

Everything else defaults to empty: no capabilities, hooks, routes, permissions or config.

## Complete example

This manifest uses every key. It is valid as written.

```toml
id = "reading_list"
name = "Reading list"
version = "1.4.0"
description = "Keeps a shared list of articles to read and adds an unread count to every page."
author = "Example Publisher <plugins@example.com>"
license = "Apache-2.0"
api_version = "0.1"
capabilities = [
    "log",
    "kv",
    "config:read",
    "entity:read:content",
    "entity:write:content",
    "http:fetch:api.example.com",
]

[[hooks]]
name = "page.props"
priority = 20

[[hooks]]
name = "entity.content.saved"

# The mount itself: /plugins/reading_list/
[[routes]]
method = "GET"
path = ""
permission = "plugin.reading_list.view"

# A literal path, guarded by a core permission.
[[routes]]
method = "GET"
path = "export"
permission = "admin.access"

[[routes]]
method = "POST"
path = "items"
permission = "plugin.reading_list.edit"

# Paths with a placeholder.
[[routes]]
method = "GET"
path = "items/{item}"
permission = "plugin.reading_list.view"

[[routes]]
method = "PUT"
path = "items/{item}"
permission = "plugin.reading_list.edit"

[[routes]]
method = "PATCH"
path = "items/{item}/read-state"
permission = "plugin.reading_list.edit"

[[routes]]
method = "DELETE"
path = "items/{item}"
permission = "plugin.reading_list.manage"

[[permissions]]
id = "plugin.reading_list.view"
title = "View the reading list"
description = "See the list and its items."

[[permissions]]
id = "plugin.reading_list.edit"
title = "Edit the reading list"
restricted = false

[[permissions]]
id = "plugin.reading_list.manage"
title = "Manage the reading list"
description = "Delete items from the list."
restricted = true

[config.list_title]
type = "string"
title = "List title"
description = "Heading shown above the list."
required = true
default = "To read"

[config.page_size]
type = "integer"
title = "Items per page"
default = 25

[config.min_score]
type = "number"
title = "Minimum relevance score"
required = false
default = 0.5

[config.show_count]
type = "boolean"
title = "Show the unread count on every page"
default = true
```
