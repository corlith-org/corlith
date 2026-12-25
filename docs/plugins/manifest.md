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
  `[[routes]]`, `[[permissions]]`, a `[config.<key>]` table or any other section) is an error.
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
| `api_version` | string | yes | – | A plugin interface version the host supports: currently `"0.3"`, `"0.2"` or `"0.1"`. What this page marks "0.3" is refused with an older one. |
| `capabilities` | array of strings | no | `[]` | Each a valid capability (see below), no duplicates, at most 64. |
| `hooks` | array of tables | no | `[]` | `[[hooks]]` entries, at most 64. |
| `routes` | array of tables | no | `[]` | `[[routes]]` entries, at most 64. |
| `permissions` | array of tables | no | `[]` | `[[permissions]]` entries, at most 64. |
| `config` | table of tables | no | `{}` | `[config.<key>]` entries, at most 64. |
| `records` | table of tables | no | `{}` | 0.3: [`[records.<collection>]`](#recordscollection) tables, at most 32. |
| `schedules` | array of tables | no | `[]` | 0.3: [`[[schedules]]`](#schedules) entries, at most 32. |
| `pieces` | array of tables | no | `[]` | 0.3: [`[[pieces]]`](#pieces) entries, at most 32. |
| `actions`, `filters`, `filter_handlers`, `slots` | arrays of tables | no | `[]` | 0.3: [working with other packages](#working-with-other-packages), at most 32 of each. |
| `content_types` | array of tables | no | `[]` | 0.3: [`[[content_types]]`](#content_types) it brings, at most 32. |
| `connections` | array of tables | no | `[]` | 0.3: [`[[connections]]`](#connections), at most 32. |
| `panels`, `cards`, `list_columns`, `list_actions` | arrays of tables | no | `[]` | 0.3: [parts of the administration](#parts-of-the-administration), at most 32 of each. |
| `account_pages`, `measures`, `redirect_rules` | arrays of tables | no | `[]` | 0.3: [public pages](#public-pages), at most 32 of each. |
| `main_page` | string | no | `""` | 0.3: the page that stands for the whole package in the administration's menu, as the `path` of an `admin` `GET` route without placeholders. The menu calls it by that route's `title`. Without this key it leads to the route `""` and shows the package's `name`; a package without either is not in the menu. Everybody sees only pages they may open. A name that is also one of Corlith's pages, or another package's, has the package's id beside it. |
| `guest_scope` | string | no | none | 0.3: a dependency whose guest ids this package shares (`visitor:guest`). |
| `guest_moved` | string | no | none | 0.3: the action (without `callers`) the host calls with `{guest, account}` when a guest signs in. |
| `optional_dependencies` | table of strings | no | `{}` | 0.3: packages this one works with where they are there, by id, each with a semver range, at most 32 and none that is in `dependencies`. They keep nothing from being enabled; one that does not run, or is out of range, answers `unavailable`. |
| `dependencies` | table of strings | no | `{}` | Other packages this one needs, by id, each with a semver range: `dependencies = { other = "^1.2" }`. At most 32; a package cannot depend on itself. It enables only while every dependency is installed, enabled and in range. A dependency grants no authority: packages talk to each other only through hooks and, since 0.3, the actions, filters and slots they declare. |
| `kind` | string | no | `"plugin"` | `"plugin"` or `"theme"`. A theme package has no `plugin.wasm`, a `[theme]` section, and none of `capabilities`, `hooks`, `routes`, `permissions`, `config`, `dependencies` or `security_critical` (all refused). Its `[theme]` section and files are described in [`docs/themes/authoring.md`](../themes/authoring.md). One id is one kind for ever. |
| `catalogues` | table of strings | no | `{}` | Interface catalogues by language (see [`[catalogues]`](#catalogues)), in plugins and themes. |
| `theme` | table | for a theme | – | The `[theme]` section of a theme package (stylesheets, zones, arrangements, fonts, tokens, options). Refused in a plugin. |
| `security_critical` | boolean | no | `false` | Declares the plugin security-critical. A plugin subscribing to `collect`, `veto` or `alter` entity hooks (`access`, `restrict_query`, `validate`, `before_delete`, `before_save`, `load`, `normalize_field`) with `entity:write:<type>` is security-critical anyway (no opt-out). While a security-critical plugin is meant to be enabled but not running, its restriction hooks deny in its place; the review warns that disabling it removes its restrictions, and an install policy may stage its upgrades. |

A plugin may offer **pieces** for the theme zones (with `api_version = "0.3"` it needs
`page:pieces`) by declaring the hook `<id>.piece` (its own
namespace) and answering it with a UI document (since 0.3) or exactly `{ "items": [{ "text": "…", "href": "/path" }] }`: at
most 20 items, plain text (no `<`, control or bidirectional-override characters), addresses that
are paths of the site or `https://` URLs. The payload is `{ "name": <the piece's name>, "page":
{ "kind", "path", "language" } }` (the page's path without a language's URL prefix, and the
page's language code). On an item's own page `page` also has `item` `{ "type", "id", "subtype" }`,
on a term's page `term`; only one the visitor may see. A piece with `cache = "none"` and `visitor:read` also
gets `visitor` `{ "account", "roles" }`; a kept one never hears of a visitor. Any other reply leaves the piece out.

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
| `records` | The plugin's own collections of records, declared as [`[records.<collection>]`](#recordscollection). |
| `mail:send` | Mail from the site's own address, or another sender in its mail settings, as text the host lays out. |
| `jobs` | Work done later, and at the times [`[[schedules]]`](#schedules) names. |
| `visits:read` | The event `page.viewed`: page views, with the item each page showed if anybody may open it, without who viewed them. Also `page.missing`, `search.performed` and `link.followed`: missing addresses, what visitors search for and followed short links, without who. Never an address. |
| `page:head` | The hook `page.head`: titles, descriptions and other typed metadata of pages. |
| `page:pieces` | The hook `<id>.piece` and [`[[pieces]]`](#pieces). |
| `media:public` | Seeing the public files of the media library, never a private one, nor one that belongs only to drafts, earlier versions and other closed items. Enough for galleries, portraits and whatever else shows pictures: ask for it instead of `media:read`. An update that asks for it in place of `media:read` needs no new consent. |
| `media:read` | Reading the media library, private files included. |
| `media:write` | Adding files to the media library and describing them. |
| `content:meta` | Addresses, page titles, descriptions, `noindex` and redirects of content. |
| `redirect:<host>` | Sending a visitor from a `POST` route to exactly this host over `https`. |
| `accounts:sign_in` | Signing visitors in through an OpenID Connect provider the host itself verifies. Never an account with an administrative role. |
| `accounts:roles` | Giving and taking back the roles an administrator listed in the setting `grantable_roles`, each with an end date. Never an administrative one. |
| `content:dates` | Setting when content was made, and when it is published or taken back by itself, with `content-save`. |
| `content:visible` | Reading published content and terms with `content-get` and `content-query`, as the visitor of the request may see them; as an anonymous visitor in jobs, hooks and kept pieces. |
| `translations:publish` | Publishing the translations it writes; without it they are drafts. |
| `content:preview` | Links that show an item's latest version, published or not, to whoever has them, for up to 90 days. |
| `page:inspect` | Reading finished public pages as an anonymous visitor finds them, from a job. Not built yet: this version answers `unavailable`. |
| `uploads` | Files visitors send with a `file` input: read in parts, keep, delete, and with `media:write` move into the media library. |
| `client:signals` | Of the request being answered: a mark that changes daily, the country, the submissions of the last hour and day, and whether the address is in a list an administrator typed. Never the address. |
| `client:address` | The address itself, for services that need it. |
| `visitor:contact` | Name and confirmed e-mail address of the signed-in person whose request it is. |
| `visitor:guest` | An id for a browser without an account, for 30 days from its first change. |
| `visitor:returning` | Remembering that a browser took part in something. |
| `files:grant` | A private file for one account or guest, with an end and a number of downloads (needs `media:read`). The event `file.served`. |
| `consent` | Recording what a visitor agrees to. Reading it needs nothing. |
| `site:gate` | Closing the site or parts of it. |
| `redirects:rules` | `[[redirect_rules]]`, and setting such rules at run time. |
| `links:short` | Addresses of this site that lead to other sites, from an administration route. |
| `site:files` | `llms.txt`, `ads.txt`, `security.txt`, an IndexNow key, additions to `robots.txt`. |
| `sitemap:pages` | The package's own public pages in the sitemap, from an administration route or a job. |
| `cards:visible` | The cards of people that the visitor of the request may see. |
| `accounts:observe` | The events `account.created` and `account.signed_in`, with the id only. |
| `accounts:ask` | From a job, whether an account the package already knows may see an item the package may read; with `accounts:observe`, which tells of every account that signs in, a package can so list who may see what; and the name of such an account, for people who may see accounts. |
| `http:fetch:configured` | Requests to the host an administrator typed into a setting of type `host`, under the rules of `http:fetch:<host>`. |
| `connections` | Requests with the site's account at another service: [`[[connections]]`](#connections). |
| `links:results` | What the core found out about the links in published content, and asking for an item's to be tried again. |
| `package:call:<id>` | Asking package `<id>`, which must be one of the dependencies, for the actions it offers this one. |

Every capability from `records` on needs `api_version = "0.3"`. **This host does not carry
them out yet:** a plugin asking for one installs, its calls answer `unavailable`, its jobs and
schedules do not run, and its public routes and webhooks are not found.

- `<type>` is an identifier (for example `content`). There are no wildcards:
  `entity:read:*` is refused.
- `<host>` is a lowercase, fully qualified DNS name (it must contain a dot), 1–253
  characters, made of labels of `a-z`, `0-9` and `-` (no label starts or ends with `-`,
  labels at most 63 characters). Refused: IP literals (`127.0.0.1`, `[::1]`,
  `2130706433`), wildcards (`*.example.com`), ports (`example.com:443`), user info
  (`user@example.com`), uppercase letters, a trailing dot, an all-numeric last label, and
  the suffixes `localhost`, `local`, `internal` and `localdomain`.
- `card` is not a `<type>`: no capability reaches account cards.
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
| `permission` | string | for an `admin` route | `""` | Permission the visitor needs; see below. Only a public route may leave it out, and then anyone may call it. |
| `audience` | string | no | `"admin"` | 0.3: `admin` (drawn in the administration area) or `public` (drawn in the site's theme, open to visitors). |
| `mount` | string | no | – | 0.3: a site path a public `GET` route is reached at instead, such as `"/events/{slug}"`; an administrator can change it. Its first segment is fixed and not `admin`, `plugins` or `api`, and it has the same placeholders as `path`. No two routes share one. |
| `webhook` | boolean | no | `false` | 0.3: a public `POST` route, without a permission, that another service calls. It has no CSRF token and no visitor, gets the raw body, the content type and its `signature_headers`, and may answer only a status and at most 1,000 bytes of text. Check the signature first. |
| `signature_headers` | array of strings | no | `[]` | 0.3: the request headers a webhook needs to check who sent it, in lower case, at most 8. Refused: whatever carries credentials, cookies or addresses, or belongs to the host. |
| `title` | string | no | – | 0.3: what the administration calls the page, such as `"New form"`, on an `admin` `GET` route without placeholders. The page Plugins links to the pages with a title and to the first one; a package that names none is linked to all, after their addresses. |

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
| `type` | string | yes | – | `string`, `integer`, `number` or `boolean`; since 0.3 also `secret`, `choice`, `text`, `list`, and for how something looks or whom it is about `colour` (`#rrggbb`), `size` (`none`, `small`, `medium`, `large`, `full`), `position` (`top_left`, `top`, `top_right`, `left`, `centre`, `right`, `bottom_left`, `bottom`, `bottom_right`), `icon` (its name), `rich_text` (the marks of a `rich_text` node) `account` (an id, chosen by who may list accounts) `host` (a host name for `http:fetch:configured`, without a `default`) and `look` (how a form is drawn, as text: [`FormLook::from_code`](authoring.md#how-a-form-is-drawn)). |
| `title` | string | yes | – | Short text, not blank. |
| `description` | string | no | `""` | Long text. |
| `required` | boolean | no | `false` | Without a `default`, the plugin cannot be enabled until a valid value is stored. |
| `default` | any TOML value | no | none | Must match `type` (see below). A `secret` has none: whoever has the package would have it. |
| `options` | array of strings | for a `choice` | `[]` | 0.3: what a `choice` chooses from, 1 to 100 different lines. Refused for any other type. |

Type matching for `default`:

| `type` | Accepted `default` |
| --- | --- |
| `string` | a TOML string |
| `integer` | a TOML integer (`5`; `5.0` is refused) |
| `number` | a TOML integer or float (`5`, `0.5`) |
| `boolean` | `true` or `false` |
| `choice` | one of its `options` |
| `text` | a TOML string of several lines, at most 20,000 bytes |
| `list` | an array of single lines, at most 200 |

What the host does with the schema (`corlith_plugin::config`):

- `config::get("<key>")` returns the value stored in the configuration document
  `plugin.<id>.<key>` if it has the declared `type`, otherwise the `default`, otherwise
  `None`. A stored value of the wrong type is never handed to the plugin (it is logged).
- Keys the schema does not declare return `None` and never reach the configuration store.
- A `required` key without a `default` must have a valid stored value before the plugin
  can be enabled; an upgrade that adds such a key needs review.
- Hosts validate a value before storing it with `Manifest::check_config_value`, and show
  effective values with `PluginManager::config`.

A `secret` is sealed with a key of the site before it is stored, and bound to its setting. Pages
and exports show a placeholder, an import carries that placeholder or this site's own sealed
value (never the secret itself), and only the plugin reads it, with `config::get`. Replacing the
site's key (`corlith db site-key-reset --key plugin-secrets`) removes every one.

A manifest without any `[config]` table keeps the schemaless behaviour: `config::get`
returns whatever is stored under the key.

## `[records.<collection>]`

Since 0.3, with the capability `records`. A collection holds JSON objects of at most 64 KiB, each
under an id of at most 128 bytes. `<collection>` is an identifier. A collection the manifest does
not declare does not exist for the plugin.

| Key | Type | Required | Default | Rules |
| --- | --- | --- | --- | --- |
| `indexes` | table of strings | no | `{}` | The top-level fields that can be filtered, sorted, grouped and summed, at most 16, each `text`, `integer`, `number`, `boolean` or `time` (`2027-01-31T08:00:00Z`, always UTC). A record whose indexed field has another type is refused; one without the field is not. |
| `unique` | array of strings | no | `[]` | Indexed fields no two records may share a value of. |
| `retain_days` | integer | no | none | Records not written for this many days are deleted, 1 to 3,650. |
| `searchable` | array of strings | no | `[]` | `text` indexes a query's `matches` looks for words in. |
| `personal` | string | no | none | The indexed text field holding the address of the person a record is about: the collection joins the site's export and erasure of personal data. |
| `personal_id` | string | no | none | The indexed text field holding that person's account or guest id, alone or as `account:<id>` or `guest:<id>`. For records without an address; a record that has one belongs to that address. Beside `personal` it also tells the host which guest ids are an address's, and so which uploads and file grants. |
| `personal_by_hook` | boolean | no | `false` | Records name people whom no field tells: the package finds them itself. Needs both `<id>.personal_export` and `<id>.personal_erase`. May stand beside `personal` or `personal_id`. |
| `not_personal` | string | no | none | Instead of all three: one sentence of 10 to 200 characters saying why nothing here is about a person. The consent screen shows it as the package's word. |

Every collection of a package that takes data from people must have one of the three, or
`corlith plugin verify` refuses it. That is a package with a public route that is not a `GET`, an
account page, or one of the capabilities `visitor:read`, `visitor:contact`, `visitor:guest`,
`visitor:returning`, `client:address`, `client:signals`, `uploads`, `files:grant`, `consent`,
`cards:visible`, `accounts:sign_in`, `accounts:roles`, `accounts:observe` and `accounts:ask`. An installation does
not refuse it: the consent screen says what is left open.

## `[[schedules]]`

Since 0.3, with the capability `jobs`: `Plugin::on_job(name, {})` is called at these times.

| Key | Type | Required | Rules |
| --- | --- | --- | --- |
| `name` | string | yes | Identifier, unique among the schedules. |
| `every` | string | one of the two | `15m`, `2h` or `1d`: five minutes to 31 days. |
| `cron` | string | one of the two | Five fields (minute, hour, day, month, weekday) in the site's time zone. |

## `[[pieces]]`

Since 0.3, with the capability `page:pieces` and the hook `<id>.piece`: what an editor can place in
a zone or in content.

| Key | Type | Required | Rules |
| --- | --- | --- | --- |
| `name` | string | yes | Identifier, unique among the pieces. |
| `title` | string | yes | Short text, not blank. |
| `description` | string | no | Long text. |
| `settings` | table of tables | no | What the editor fills in when placing it, written like `[config.<key>]`. No `secret`: a placement is content. |
| `cache` | string | yes | `page`: the same for every visitor, kept with the page until the plugin's records or settings change. `none`: built for each request; pages showing it are not cached. |
| `outline` | boolean | no | Since 0.3: `page.outline` in the payload is the headings of the item or term whose page it is, as this visitor sees them: `[{ "level", "text", "anchor" }]`, at most 200. |

## `[[content_types]]`

Since 0.3: a subtype of `content` the site gets when the package is enabled, after the administrator
saw it on the consent screen. A subtype the site already has under that name is never touched. The
type and its items stay when the package goes. Items are ordinary content: revisions, translations,
search and the sitemap work as for any other. Price, stock, seats and whatever else changes with
orders belong in records.

| Key | Type | Required | Rules |
| --- | --- | --- | --- |
| `name` | string | yes | Identifier, unique in the manifest. |
| `label` | string | yes | One line. |
| `description` | string | no | Several lines. |
| `fields` | array of tables | no | At most 50, see below. |
| `full` | array of strings | no | The fields on an item's own page, in order. |
| `summary` | array of strings | no | The fields in listings, in order. |
| `address` | string | no | Address pattern with a fixed first segment: `/events/{title}`. |

Each `[[content_types.fields]]` has a `name`, a `label`, a `type`, and optionally a `description`,
`required`, `many` (any number of values) and `per_language` (each translation has its own value).
The types are `text`, `long_text`, `formatted_text`, `integer`, `decimal`, `boolean`, `datetime`,
`email`, `url`, `list` (one of its `options`), `entity_reference` (to an item of the entity type
`target`) and `file` (of the media library).

## `[[connections]]`

Since 0.3, with the capability `connections`: an account of the site at another service. An administrator
signs in there once, on a page of the host. The host keeps the tokens sealed, renews them and adds them to
the package's requests; the package never sees one.

| Key | Type | Required | Rules |
| --- | --- | --- | --- |
| `name`, `title` | string | yes | Identifier; one line. |
| `authorize_url`, `token_url` | string | yes | The provider's `https` addresses, without a query. |
| `hosts` | array of strings | yes | 1 to 10 host names the token is sent to. Nothing else is reached with it. |
| `scopes` | array of strings | no | At most 20, shown on the consent screen. |
| `client_id`, `client_secret` | string | yes | The settings that hold what the provider gave the site: one of type `string`, one of type `secret`. |

## Parts of the administration

Since 0.3. For each, the host calls the `action` named, one of the package's `[[actions]]` without
`callers`, with an input of the SDK's `admin` module, and holds the answer to the type beside it.
Each has a `name`, a `title` and an `action`; all but a card have an `entity_type`, for which the package
needs `entity:read:<type>`.

- **`[[panels]]`**: beside the form of an item (`PanelInput`, `PanelAnswer`), of these `subtypes` or, left
  out, all. It sees the draft as it is written, and may propose values for its fields, which the person
  takes over or not. It never saves.
- **`[[cards]]`**: on the dashboard of whoever holds the `permission`, one of the package's own
  (`CardInput`; the answer is a document). Kept for `cache_minutes`, 1 to 1,440, 15 when left out.
- **`[[list_columns]]`**: one line of plain text per item in the content list (`ColumnInput`,
  `ColumnAnswer`).
- **`[[list_actions]]`**: something to do with chosen items (`ListActionInput`, `ListActionAnswer`), several
  at once with `bulk` set to `true`, after the question `confirm` if there is one. Only items the person may edit
  are offered.

## Public pages

Since 0.3.

```toml
[[routes]]
method = "POST"
path = "send"
audience = "public"
challenge = true

[[routes]]
method = "GET"
path = "orders"
audience = "public"
signed_in = true

[[account_pages]]
title = "My orders"
route = "orders"

[[measures]]
name = "partner"
what = "clicks"
pattern = "partner.example.com"

[[redirect_rules]]
pattern = "/products/"
kind = "starts_with"
target = "/shop"
status = 301
```

- **`challenge`** on a public `POST` route: the host tells people from machines (a hidden field, the
  time taken, a proof of work, an accessible question) before the package sees the request.
- **`signed_in`** on a public route: the host sends everyone else to sign in.
- **`[[account_pages]]`**: a page (`title`) in every signed-in person's own area, answered by a `GET`
  `route` with `signed_in = true`. The site lists them at `/account`, which its public pages link to
  beside "Log out": only pages of running packages that this person may open (the route's
  `permission`, and whatever closes parts of the site). The title is translated by the package's
  catalogues where they have `pkg-<id>-account-<route>`, the route's slashes, dots and underscores
  written as hyphens.
- **`[[measures]]`** (`visits:read`): what the site's own script counts, for the event
  `page.measured`. `what` is `clicks` (with a `pattern`: a path or a host), `downloads`,
  `outside_links`, `submissions` (forms that send something, not searches), `scroll_depth` or
  `time_on_page`. A `pattern` is the start of a path of this site (`/shop`) or a host, with a path if you
  like (`partner.example.com/offer`). Downloads are links to files of the site and links marked as
  downloads. The script is loaded only on pages where something is counted; it sets no cookie, keeps
  nothing in the browser, and counts nothing for those who may open the administration.
- **`[[redirect_rules]]`** (`redirects:rules`): where a path that would answer 404 leads. `kind` is
  `exact` (when left out), `starts_with` or `expression` (a regular expression over the whole path,
  whose groups the `target` takes as `$1` to `$9`, never in its first segment). The target is a page
  of this site; `status` is 301, 302, 307, 308, or 410 without a target.

## Working with other packages

Since 0.3. A package never gets another's data or rights: it asks, and the other answers with its
own capabilities. What goes over in either direction has a *shape*, written as a type (`"text"`,
`"integer"`, `"number"`, `"boolean"`, `"time"`, or `"json"` for anything), a table of fields (a name
ending in `?` may be left out) or a list of one shape in brackets. The host refuses whatever
does not have exactly the declared shape. At most 100 fields, four levels deep, 1,000 entries in a
list and 128 KiB.

```toml
optional_dependencies = { tickets = "^1.0", cart = "^1.0" }
capabilities = ["package:call:tickets"]

[[actions]]
name = "seats_left"
callers = ["tickets"]
input = { event = "text" }
output = { left = "integer", "note?" = "text" }

[[filters]]
name = "price"
input = { cents = "integer" }
output = { cents = "integer" }

[[filter_handlers]]
package = "cart"
filter = "lines"
priority = 10

[[slots]]
package = "tickets"
piece = "buy"
```

- **`[[actions]]`**: what the package does when asked (`Plugin::on_action`). `callers` is `"any"`
  (whoever holds `package:call:<id>`) or a list of packages; left out, only the host itself asks,
  for what else in the manifest names the action. `input` and `output` are shapes, no fields when
  left out.
- **`[[filters]]`**: a value others may change. The package calls each handler itself and decides
  what it accepts of the answer (`package::filter`).
- **`[[filter_handlers]]`**: a `filter` of the dependency `package` this package answers (`Plugin::on_filter`).
  Lower `priority` first, then by package id.
- **`[[slots]]`**: a `piece` of the dependency `package` this package's documents may show (`UiNode::piece`). A
  document showing any other is refused.

A call goes through at most three packages and never through one twice. A restriction hook
(`access`, `restrict_query`, `validate`, `before_delete`) may not ask another package: its decision
is remembered, and nothing would forget it when the other package's data change.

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
api_version = "0.3"
```

Everything else defaults to empty: no capabilities, hooks, routes, permissions or config.

## Complete example

This manifest uses every key but those marked 0.3. It is valid as written.

```toml
id = "reading_list"
name = "Reading list"
version = "1.4.0"
description = "Keeps a shared list of articles to read and adds an unread count to every page."
author = "Example Publisher <plugins@example.com>"
license = "Apache-2.0"
api_version = "0.3"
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
