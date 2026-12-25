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
  currently `"0.3"`, `"0.2"` or `"0.1"`), `capabilities`, `dependencies` (other package ids with
  semver ranges; they grant no authority), `security_critical` (see "Hooks and
  capabilities"), `kind` (`"plugin"`, the default; `"theme"` is a theme package with a
  `theme` table and no code, see [the theme guide](../themes/authoring.md)) and the tables
  `hooks`, `routes`, `permissions` and `config` below. A plugin may offer pieces for the
  theme zones through the hook `<id>.piece` (manifest.md describes its reply).
- `hooks` (`[[hooks]]`): `name`, optional `priority` (`-1000..=1000`, default `0`, lower
  first).
- `routes` (`[[routes]]`): `method` (`GET`, `POST`, `PUT`, `PATCH` or `DELETE`), `path`
  (relative to the mount: `""`, `items`, `items/{id}`), `permission`. Since 0.3 also
  `audience` (`admin`, the default, or `public`), `mount` (a site path for a public page),
  `webhook` and its `signature_headers`.
- `permissions` (`[[permissions]]`): `id` (must start with `plugin.<id>.`), `title`,
  `description`, `restricted`.
- `config` (`[config.<key>]`): `type` (`string`, `integer`, `number` or `boolean`; since 0.3
  also `secret`, `choice`, `text`, `list`, `colour`, `size`, `position`, `icon`, `rich_text`, `account` or `host`),
  `title`, `description`, `required`, `default`,
  `options` (of a `choice`). The administrator gets a settings form made from it. Keep keys and
  passwords in a `secret`: it is sealed at rest and never shown or exported.
- `records` (`[records.<collection>]`, 0.3): `indexes` (`text`, `integer`, `number`, `boolean`
  or `time`), `unique`, `retain_days`, and whom a record is about: `personal`, `personal_id`,
  `personal_by_hook` or `not_personal` (see "A person's data").
- `schedules` (`[[schedules]]`, 0.3): `name`, and `every` or `cron`.
- `pieces` (`[[pieces]]`, 0.3): `name`, `title`, `description`, `settings`, `outline`, `cache` (`page` or
  `none`).
- `catalogues` (`[catalogues]`): interface catalogues by language, paths of `.ftl` files
  among the package's assets: `catalogues = { en = "locales/en.ftl", fr = "locales/fr.ftl" }`.
  See "Translating a package" below.

Unknown keys are errors. Text must not contain control or bidirectional-override
characters.

## Translating a package

A package translates its own texts with [Project Fluent](https://projectfluent.org)
catalogues, one per language, declared in `[catalogues]` and shipped as assets. Every message
id starts with `pkg-<id>-` (a package can never change Corlith's wording or another package's).
Today the catalogues translate the titles of its `account_pages` (`pkg-<id>-account-<route>`) and the
titles and descriptions of the package's permissions:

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

### The capabilities of interface 0.3

These need `api_version = "0.3"`. **The host checks them already but does not carry them out yet:**
every call answers `unavailable`, no job runs, and public routes, webhooks, `page.head` and
`page.viewed` are not served. The SDK's `mock` host does all of it, so a plugin can be written and
tested now.

| Capability | Grants | Does not grant |
| --- | --- | --- |
| `records` | `store::…`: put, get, delete, query (at most 200 at a time), aggregate and increment in the collections the manifest declares. Every record has a version: `store::create` and `store::replace` fail with `conflict` if someone else was faster, and `store::increment` changes a number in one step, within a floor and a ceiling. `store::batch` makes up to 50 changes, all or none; `Query::matching` finds words in `searchable` fields. | Any collection not declared, or of another plugin. Filtering or sorting by a field that is not indexed. |
| `mail:send` | `mail::send`: a message of headings, text, links, buttons and pictures of this site, from the site's own address. A `bulk` message names a public `POST` route that unsubscribes the reader. | Choosing the sender, HTML, or learning whether an address is on the site's suppression list. |
| `jobs` | `jobs::enqueue` and `jobs::cancel`, `[[schedules]]`, and `Plugin::on_job`. A job may run twice: write it so that this does no harm. | – |
| `visits:read` | The event `page.viewed`, in batches: path, `item` (type, id and subtype of what the page showed, if anybody may open it), referring host, campaign, kind of device, language, country if known, and a hash that changes daily. | Addresses, full user agents, who the visitor is. |
| `page:head` | The hook `page.head`: reply a `Head` (title, description, robots, canonical address on this site, Open Graph, verification tokens, JSON-LD). | Any other tag, or changing what another handler replied. |
| `page:pieces` | The hook `<id>.piece` and `[[pieces]]`. | Placing a piece: an editor does. |
| `media:public` | `media::get`, `media::query` and `media::read`, for public files only. In a page show the address in `renditions` of the `MediaItem`: the site makes these versions after the upload, so the first visitor gets them too. | Private files, not even one the package saved itself; files that belong only to what visitors may not see, such as a picture in a draft, in its text or in an earlier version (where hundreds of them stand in a row, a page of `media::query` may hold fewer files than asked for, even none, and nothing need follow it: go on while there is a `next`, and hand the cursor back as it is, with the same `search` and `kind`: it is no id, and an id is refused as `invalid`); attaching files to mail and `files::grant`, which need `media:read`. |
| `media:read` | `media::get` and `media::query`, private files included (a new site has the renditions `medium`, 800 wide, and `large`, 1600 wide: show one, not the original, and do without where a site has none), and answering with a file (`Response::file`). | Changing anything. |
| `media:write` | `media::save` (at most 8 MiB, its type decided from its bytes) and `media::update`. | Types the library refuses. |
| `content:meta` | `meta::get` and `meta::set`: address, page title, description, `noindex` and redirects of an item. | The item itself; an address that is another's (`conflict`); account cards. |
| `redirect:<host>` | `Response::redirect` from a `POST` route to exactly this host over `https`. | Any other host, or a redirect from a page that is only looked at. |
| `accounts:sign_in` | `accounts::…`: signing a visitor in with an identity the host verified. Needs `redirect:<host>` for the provider, a `secret` setting and a public `GET` route to come back to. | Tokens, or accounts with an administrative role. |
| `accounts:roles` | Giving a role until a date, and taking it back. Needs a setting `grantable_roles` of type `list` without a default, where an administrator lists them. | Roles not listed, administrative roles, roles someone else gave. |
| `entity:read:<type>`, `entity:write:<type>` | With 0.3 also `items::…`: filters by author, terms, dates, stage, language and fields; formatted text (`texts`, in the format the administrator chose for the package); stages; translations as drafts; positions in lists of the package's own. | Choosing a text format, or a page made of parts: a person does. |
| `content:dates` | A creation date, `publish_at` and `unpublish_at` in `items::save`. | Getting round the review stages. |
| `content:visible` | `items::get` and `items::query` on `content` and `term`: only what is published, and of that what the visitor of the request may see; in a job, a kept piece or a hook without a visitor what anyone may see. Ask for it instead of `entity:read:<type>` for whatever shows content. | Drafts, versions that wait, hidden fields, filters on fields while something hides fields, or a count. The hooks on entities may not ask: they decide it. |
| `translations:publish` | `publish` in `items::translate`. | – |
| `content:preview` | `items::preview` and `items::withdraw_preview`: a signed address that shows one item's latest version, for up to 90 days. | Links another package made. |
| `page:inspect` | **Not built yet:** this version answers `unavailable`. `items::page_snapshot`, from a job: landmarks, headings, links, pictures, field labels and colour pairs of a finished public page. | The page's markup; pages an anonymous visitor may not see. |
| `uploads` | `uploads::…`: the files visitors send with a `file` input. The form gives an id; the type is decided from the bytes; the file is deleted after 24 hours unless kept, and `uploads::promote` (with `media:write`) moves it into the library. At most 100 files and 200 MB a day from one address; a kept file is downloaded through an administration route of the package that answers with it. | Files sent to another package. |
| `client:signals` | `visitor::signals` and `visitor::is_listed(setting)`. | The address, or asking about ranges of the package's own choice: that would give the address away. |
| `client:address` | `visitor::address`. | Addresses of requests the package does not answer. |
| `visitor:contact` | `visitor::contact`, for the person whose request it is. | Anybody else's. |
| `visitor:guest` | `visitor::guest`, and `visitor::guest_or_new` from a request that is not a `GET`. For somebody signed in there is no guest id. When a guest signs in, the action `guest_moved` names is called once with both ids; if any package fails it is called again a minute later, so it must bear being called twice. File grants of the guest follow by themselves. | Another package's ids, unless both share a `guest_scope`. |
| `visitor:returning` | `visitor::remember` (not from a `GET`) and `visitor::is_remembered`. | – |
| `files:grant` | `files::grant` and `files::revoke`, with `media:read`, for a private file the package saved itself; every request for the file counts as a download, also one for a part of it. The event `file.served`. | Files of the library or of another package. |
| `consent` | `visitor::set_consent`, from the request in which the visitor chose. `visitor::consent` needs no capability. | – |
| `site:gate` | `site::set_gate`: rules by path, content type, item and time; who passes (roles, a password in a `secret` setting that the host asks for, private links an administrator makes); what others see. Every package's rules hold together: a visitor passes all of them. See ["Closing parts of the site"](#closing-parts-of-the-site). | Closing sign-in, the administration or health checks; seeing what a visitor typed. |
| `redirects:rules` | `site::set_redirects` and `redirect_rules` in the manifest. | Leading to another site. |
| `links:short` | `site::set_short_link`, only from an administration route that is not a `GET`. The path is one nothing else answers (`conflict` otherwise), and a page made there later wins. The target is `https` or a path of this site; `sponsored` keeps search engines from following it. A package has at most 5,000 (`limit`). Links go with their package. | Keeping a target secret: a short link is public to whoever guesses its path. Making one from a visitor's request. |
| `site:files` | `site::set_file`. | Other names; hiding the whole site in `robots.txt`. |
| `sitemap:pages` | `site::set_sitemap(&[SitemapPage])`: up to 5,000 of your public pages, each by the path of its route (`items/red-shoes`) and when it `changed`, in place of those named before. Name them again when they change. | Paths of others. Left out without an error: what is no public `GET` route, needs signing in, or is closed by `site:gate`. |
| `cards:visible` | `visitor::cards`. Cards a gate closes to the visitor belong to what is hidden: whatever implements this service has to ask the gate (`site:gate`) as well as each person's own choices. | A total, or a search in what is hidden. |
| `accounts:observe` | The events `account.created` and `account.signed_in`. | Names and addresses. |
| `accounts:ask` | `items::viewable_by` and `items::latest_viewable_by`, only from a job: which of up to 100 items one account may see, before a mail tells it of them. The items are ones the package may read itself (`entity:read:<type>`, or `content:visible` for published ones that anyone may see). `visitor::account_name`, and in a job `account_name_for` a mail's reader: `None` unless that person may see the site's accounts. | A list of accounts. One call is about one account, but a package with `accounts:observe` too learns of every account that signs in and can ask for each: **the two together tell it who may see what**, and administrators are told so. Whether an item is hidden or not there, or an account blocked or gone: all are "no". After a deletion the answer is no for everybody: tell those of it whom the package had told of the item. |
| `mail:send` | With 0.3 also `mail::deliver`: to an address, an account or everybody with a role; `reply_to`, copies, up to 10 files of 5 MB together (`uploads`, `media:read`), a `sender` from the list `mail::senders` gives (the site's own address, and those an administrator added and their readers confirmed; any other is `invalid`), `tracking` that the message states. The event `mail.result`. | Learning the addresses of an account or a role, or how many there are. |
| `http:fetch:configured` | `http::fetch_configured(setting, …)`. | Hosts in settings of another type. |
| `connections` | `connection::state` and `connection::fetch`, to the `hosts` of a connection. | The token, a header `authorization` of its own; an answer that repeats the token is withheld. |
| `media:write` | With 0.3 also `media::import`: a picture from a host the package may fetch from. | Anything but a picture. |
| `media:read` | With 0.3 also `media::read`: a picture's bytes, scaled, up to 1 MiB. While the site is busy scaling, a narrower version that is ready, or `conflict`: then leave the picture out or point at a rendition, never at the original. | Private pictures the package did not save. |
| `links:results` | `links::query` and `links::recheck`. | Having an address of its own choice checked: that would send data out in it. |
| `package:call:<id>` | `package::call`: asking a dependency for the actions it offers this package. See ["Working with other packages"](manifest.md#working-with-other-packages). | The other package's data or rights. Calls more than three packages deep, or in a circle. |

`package::filter` needs no capability: it lets the packages that answer one of this package's
`[[filters]]` propose another value, in turn. Check each answer in `accept`, as if a stranger had
sent it: a price may be negative, a total may not add up.

**Acting as the visitor.** With `as_visitor`, a function of `items` works in the name of the person
whose request the package answers: with their rights, formats, stages and access to fields, and never
more than the package's own grant. It works only while answering a request of somebody signed in,
and writes only when that request was not a `GET`; a hook, a job or a schedule has no visitor. The
revision names both.

**An item by its address.** `items::at("content", "/about", &options)` gives the item of that type at
an address of the site (without the prefix of a language), with the rights of `items::get`; `None` also
stands for one that is there and may not be shown.

**Several formatted texts.** A field that holds several takes them all in `text_lists` of `ItemSave` and
`Translation` (at most 100, in order, in place of those there are); `texts` stays for one.

**JSON files.** A `file` input of a form in the administration may accept `json`: the host checks that it is
one JSON value and hands it over as data. On the public site such a file is refused.

**Showing content.** With `content:visible`, `items::get` and `items::query` answer as the visitor
sees the site, with or without `as_visitor`, also when nobody is signed in. A package that holds
`entity:read:<type>` too reads everything unless it says `as_visitor`. Pass `next` back as it is: it
belongs to that query and that visitor. A piece with `cache = "page"` is drawn anew when content or a
term changes. Do not keep an answer yourself: it was for one visitor, and may be taken back.

**Before showing anything about an item** (a comment, a review, a related post), ask
`items::viewable` which of up to 100 items the visitor of this request may see. It needs no
capability, and neither does `site::info`: the site's name, address, languages, time zone, date
format and currency.

A content type (`content_types`, see the manifest reference) has a `label`, `fields`, `full`,
`summary` and an `address`; a field has a type (`long_text`, `formatted_text`, `decimal`, `datetime`,
`email`, `url`, `entity_reference`, `file`…) and may have `many`, `per_language` and `target`.

**Whose request.** What is about "the visitor" works while the package answers one: a route, or a
piece with `cache = "none"`. What sets a cookie works only when that request was not a `GET`, so a
page view never does. What changes the site for everyone (`site::set_…`) works only from an
administration route that is not a `GET`, or from a job.

**Events.** Name the event under `[[hooks]]`; `on_hook` gets a batch, at most 200, of the type of its name
in `events` a few seconds later. With `visits:read`:

| Event | What an entry holds | What is not told |
|---|---|---|
| `page.missing` | `at` (to the minute), `path` as asked for (no query, at most 200 characters), `referrer` (the host only), `count` | Paths of the administration, accounts and other reserved places; addresses a package's page answers; those of drafts and other closed items; paths with an `@` or what looks like a secret from a link |
| `search.performed` | `at`, `words` (at most 100 characters), `results` (how many), `page` (from 1), `language` | Words that look like a mail address, a card or a phone number, and searches that were nothing else; programs; searches through the web API |
| `page.measured` | `at`, `measure` (the `name` of your `[[measures]]` entry), `path` of the page, `value`: how often since the last message, at most 100; for `scroll_depth` the percent and for `time_on_page` the seconds, once for each page, when it is first left or hidden | Which link it was, what a form held; pages that may not be named, as above; measures of other packages; programs |
| `piece.interacted` | `at`, `piece` (its name), `placement` (the id of the place it was put in), `interaction`, `count`. `view`: it came into sight, once for each page, and one in a window when that opens; `click`: a link or a button in it; `dismiss`: a bar or window was closed; `submit`: a form in it was sent | On which page, which link, what a form held; pieces of other packages, also inside yours; programs |
| `link.followed` | `at`, `path` of your short link, `referrer` (the host only), `campaign` (`utm_campaign`), `device` | Links of other packages; programs |

None names a visitor, and those who may open the administration are not counted. Nor is anyone whose
browser sends `Sec-GPC: 1` or `DNT: 1`: of them none of these events tells you, nor `page.viewed`. A visitor can still type
a name into a search: delete what you keep after a while. Events wait in memory, so a server that stops
may lose the last seconds, and a flood is cut off: do not bill by them. `link.followed` is sent when a
short link (`links:short`) has led a visitor on. `page.measured` and `piece.interacted` are what visitors' browsers say: anybody can make numbers up, so do
not decide by them who gets something. `search.chosen` may be named, but this
version does not send it yet. What is about a package's own piece, link or file reaches that package only.

**Updating part of a page.** A `region` node has an `id`; forms and buttons inside an `updates` node put
what they answer in place of the region it names. A region may ask for itself again (`refresh`) every
ten seconds or more. Neither is a page view (`page.viewed`). A refresh does not keep the visitor signed in,
and counts towards a limit of its own, 240 a minute for one client; it does use the package's running time,
so answer it cheaply and write nothing in it.

**In the administration**, `panels` (`entity_type`, `subtypes`), `cards` (`permission`, `cache_minutes`),
`list_columns` and `list_actions` (`confirm`, `bulk`) each name an `action` of the package that
`Plugin::on_action` answers with a type of the SDK's `admin` module. The `from` of such a call is
`CallFrom::Host`, and no other package can make it. The input `account` lets a person who may list accounts
pick one, and the input `connection` is where an administrator signs in at a service.

Your main page is in the administration's menu for everybody who may open it: the route `""` by the
package's name, or the one `main_page` names, by its `title`. A dashboard card without anything but
headings is not shown, so answer an empty `body` when there is nothing to say. One that fails is not shown
either; whoever may administer plugins is told which.

`connections` in the manifest have an `authorize_url`, a `token_url`, `hosts`, `scopes`, a `client_id` and
a `client_secret`.

In the manifest, a route may have a `challenge` or be for the `signed_in` only; `account_pages`
(`title`, `route`), `measures` (`what`: `clicks` with a `pattern`, `downloads`, `outside_links`,
`submissions`, `scroll_depth`, `time_on_page`), `redirect_rules` (`pattern`, `kind`: `exact`,
`starts_with` or `expression`, `target`, `status`), `guest_scope` and `guest_moved` are in the manifest
reference.

The manifest declares what a package offers and expects of others: `actions` (`name`, `callers`,
`input`, `output`), `filters` (the same without `callers`), `filter_handlers` (`package`, `filter`,
`priority`), `slots` (`package`, `piece`) and `optional_dependencies`. `searchable` belongs to a
collection of records.

### A person's data

An administrator can export and erase what plugins keep about one e-mail address. The host finds by
itself: records of collections with `personal` or `personal_id`, queued jobs and messages that name
the person, their uploads (also after `uploads::promote`), private files only their records name,
file grants and submissions. A job that names them is deleted whole, so queue one job per person.
Mail sent *from* their address (a `sender`) belongs to its readers: it is neither exported nor deleted
unless it is to them too, and what still waits goes out from the site's own address.

**Do not keep what visitors sent as content items** (`content-save`), not even unpublished ones: a form's
answers, an order, an application. Keep them in a collection with `personal` or `personal_id`. Content is
the site's own text: the host does not search it for a person, so it is in no export and no erasure of
theirs; everybody who may read drafts sees it; and a language model that the site allows
`unpublished_content` is sent it as content, never as `personal_data`.

What is in the key/value store only the package understands, and so are records that name people
somewhere in a text or a list: declare such a collection `personal_by_hook = true`. If the package
keeps anything about people in either, declare **both** hooks, `<id>.personal_export` and `<id>.personal_erase`:

```rust
fn on_hook(&self, hook: &str, payload: Value) -> Result<Value> {
    if hook.ends_with(personal::EXPORT) || hook.ends_with(personal::ERASE) {
        // { address, accounts, guests, next }
        let person: personal::Person = serde_json::from_value(payload)?;
        let key = format!("wishes:{}", person.address);
        if hook.ends_with(personal::EXPORT) {
            let found = kv::get_json::<Value>(&key)?.into_iter().collect();
            return Ok(json!(personal::Found { found, next: None }));
        }
        let erased = u64::from(kv::get(&key)?.is_some());
        kv::delete(&key)?;
        return Ok(json!(personal::Erased { erased, ..Default::default() }));
    }
    Ok(payload)
}
```

`personal_erase` runs before the host deletes the person's records, so they can still be read. The
host waits at most 20 seconds a call, and no longer than `plugins.call_timeout_ms`. An error, another
answer, a plugin that is turned off, one that takes data from people and has values but no hooks,
and values or undeclared records that still name the person are each shown to the administrator as
not done. Never answer for something that was not deleted; being asked twice must do no harm.

- **Something has to stay for now**, such as the only address a form sends its mail to: say so in
  `Erased::left`, one sentence each, with what to do about it ("The form “Contact” sends its mail to
  this address only: choose another, then erase again."). The administrator sees it as plain text and
  as your package's words: one line of at most 300 characters each, the first 50. An erasure that
  left anything is not reported as complete.
- **Much to go through**: answer a part of it with `next`, any text of up to 1024 bytes, and the hook
  is called again with it in `Person::next`, each call within its own limit. After 100 calls, or
  16 MiB of answers, the host stops and reports the package as unfinished; what it said until then
  counts. The same `next` twice is a failure. Deleting while you page is safe with the `next` of
  `store::query`, which is a place and not a number.
- **A collection with `personal_by_hook`** is not listed as unreached in an export once the hook has
  answered to the end. After an erasure it is, while any of its records still names the person.

## Closing parts of the site

`site::set_gate` replaces all rules of the package (`site:gate`). A rule names what it closes (a
path and everything below it, a content type, an item, a time; none of them: the whole site), who
passes, and what others see: a page of the site they are sent to, a document of the package, a
short message beside the item's title and summary, or nothing at all (`not_found`). Write rules as
`GateRule { …, ..GateRule::new(name, answer) }`, so that later choices need no change of yours.

- **Always open:** the administration, signing in, a person's own account, the health check, files
  and the site's text files. A rule for one of them is refused (`invalid`), one for the whole site
  does not reach them. Whoever may open the administration passes every rule. So do packages' pages
  that sign people in, the package's own pages, and the page a rule sends visitors to.
- **Who passes:** one of the rule's `roles`; whoever knows the password in the `secret` setting that
  `password_setting` names (the host asks for it on a page of its own; ten tries a minute per
  client, 60 per network and 600 per rule, on each server; the package never sees what was typed);
  whoever was given a private link, which an administrator makes and ends under *Plugins, What
  plugins do to the site*. A new password ends the passes gained with the old one. Signing out ends
  every pass of that browser. Links end when the package is removed, and when their rule is no
  longer set or no longer allows them; setting it again does not bring them back.
- **Who never passes:** an account with one of the roles in `kept_out`, whatever other roles,
  password or private link it has, and also if it may see unpublished items; not those who may open
  the administration. A name no role has keeps nobody out: *What plugins do to the site* warns of
  it. "Everybody but some" is `roles: ["anonymous", "authenticated"]` with `kept_out`: such a person
  who signs out is a visitor like any other, so it keeps nobody from what every visitor sees.
- **For how long:** `stay` says how long a password lets somebody in, `{"days": 1}` to
  `{"days": 90}`, or `"browser"`: until the browser closes, and a day at most, because browsers may
  bring such cookies back. Without it, 30 days. A shorter time counts at once, also for those who
  are in. A private link has its own time, 30 days at most.
- **What stays open:** `except` lists up to 20 exceptions, by `path`, `subtype` and `item`; all that
  one names must hold. An item is open or closed as a whole, at every address, in lists and in the
  web API: by a path it is left open only if each of its addresses that the rule closes, one in every
  language, is below a path left open: name them all. A translation goes with its original. `"/"` is the start
  page alone, and the item that is the site's home page, if there is one. An address where
  nothing is stays closed like the rest. What one rule leaves open another may close. While the
  whole site is closed, what is left open has no menus, and the web API and shared previews stay
  closed.
- **After signing in** people come back to the page they were kept from, also after a second step.
  Only pages of this site are taken. Somebody who registers first, or comes in by a package's own
  sign-in, is not led back.
- **Not found:** the answer is the one an unknown address gets, under each address of the item, in
  the web API and where an old address would have led to it. No way in is shown, so tell people the
  address yourself (`/login`, `/login/pass/<package>/<rule>`); that address does say that there is
  such a rule. Times of answers are close, not equal. It holds against every other rule, of any
  package: none of them names the item, by its title or by a redirect. Where another rule closes the
  address itself, or the whole site, visitors get that rule's answer, as they do where nothing is.
  If the item is the site's home page, `/` shows the list of the newest items instead.
- **The order of rules matters:** the first one not passed that closes an address answers there, in the
  order of the packages and of each package's rules. A `not_found` rule for a path that stands before
  a holding page for the whole site makes everything below that path answer 404 in place of the
  holding page.
- **Whoever may see unpublished items** of a type still finds a closed item of it in lists and in the
  web API, also where a rule for its address refuses them the page; not if a role of theirs is in
  `kept_out`.
- **Closed for a while:** a document with the status `soon` may say in `retry_after` after how many
  seconds to ask again, 30 days at most. The host says less where the rule ends sooner.
- **Ask for a long password.** The limits slow guessing down, they do not end it: a short one of
  digits alone can still be found from many networks. While a network or a rule has used up its
  tries, the right password is refused too, for up to a minute at a time.
- **A private link is a password in an address.** The site's own access log leaves it out; a proxy or
  another service in front of the site that logs whole addresses records it.
- **A path is meant in every language:** name it without a language's address (`/search`, not
  `/fr/search`, which is refused, also for the page a rule sends others to). If a language is added
  later whose address a path begins with, the rule closes the rest of the path in every language;
  `/fr` alone then closes the whole site.
- **What is closed is closed everywhere:** under each address of the page, in lists, search, feeds,
  the sitemap, menus, the web API, the private files of an item, and in what packages are told
  visitors may see. The web API takes no passes, only roles; while the whole site is closed it
  answers nobody else. While there is any rule no page is kept for other visitors. An account's card
  is closed by its item, its type (`card`) or `/cards`; the name beside an open item stays.
- **Still reachable:** a *public* file of the media library, by its address, and an item through a
  signed preview link an editor shared (not while the whole site is closed). Make files private
  that must not leave a closed part.
- **When something fails, it stays closed:** rules hold when the package crashed or waits for an
  update, and end when an administrator switches it off or removes it, or approves a version without
  `site:gate`: such an update always waits for approval, and when a first version with `site:gate`
  fails its probation, the one before it does not come back by itself. The administration says so
  under *What plugins do to the site*. Rules that cannot be read answer with an error.
- **Several servers:** each learns within about two seconds that a site's *first* plugin was
  installed. Until then a server that has not may still show what that plugin closed at once.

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
- **Account cards** are closed to plugins: a manifest asking for `entity:read:card` or
  `entity:write:card` is refused, no `entity.card.*` hook reaches a plugin, and the host refuses
  every call that names the type. A card's fields have audiences their owner chose, which a
  capability cannot stand in for.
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
  `saved` or `revision_created` notification: the item as stored did not change. The event
  `entity.<type>.pending_saved` says that there is one, and of which item. Making it
  current is an ordinary update. `validate` refuses (key `status`) any save that would change a
  staged item's stage or published state without a move.
- The administrator's consent screen lists every hook with what it lets the plugin see and
  change (`PluginManager::review`), including what it learns about the visitor.
- Notifications and read-only deliveries (whose reply cannot change anything) run off the
  caller's path, in a bounded background lane *of the plugin's own* with a short deadline
  (`Limits::max_background_calls_per_plugin`, `background_timeout`); when a plugin's lane
  is full its own deliveries wait or are dropped, never another plugin's.
- A notification your plugin had no place for, or that came while it was suspended, is kept in the
  database and delivered later, by any server and after a restart too: expect it late, out of
  order and now and then twice, so read the item again rather than trust the order. At most 10,000
  are kept for one plugin, for three days, each up to the site's limit for a job's payload;
  administrators are told when a plugin is far behind or missed some. Not kept, but dropped and
  counted (`PluginManager::admission_stats`): page views, the counts of `page.*`, `piece.*`,
  `search.*`, `link.*` and `file.*` events, and read-only deliveries. A delivery that ran and
  failed is not repeated.

### What a failed delivery means

Every call is admitted in this order (`corlith_plugin::admission`): a fresh cached decision
(restriction hooks only, below); the plugin's circuit breaker; its own queue; its time
budget (`Limits::call_budget` per `call_budget_interval`, checked once the call has a
running slot and counting the calls still in flight, so queued calls cannot overshoot
it; what it counts is below); then a shared lane for the hook class. Breaker, queue and budget are **partitioned by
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

**What the budget protects from.** A plugin that always answers just under the timeout is never a
fault, so no breaker stops it. Without a budget it would hold the site's running slots and the
processor all the time (second review N4), whoever is anonymous could use up what administrators'
access checks need (third review T4), and calls queued before a check would run past it (T5).

**What counts.** The time a call holds a running slot: what the guest computes, what it sleeps, and
what it waits for in most host calls. **Not** what it waits for the site's own database (`kv`,
`records`, `config`, `mail::send`, `jobs`) or another server (`http::fetch` and its configured
form): in a rush each order waits for those before it, and that is not the plugin's load. For that
time the call gives its slot back and stands in a waiting place. Nor the time the host works at the
site's content and library (`entity`, `content`, `media`, `uploads`), such as adding a file on a slow
machine: the call keeps its slot, and that time is charged to the allowance for the database (45
seconds a minute for each turn of the class) instead. The time a single call may take
(`plugins.call_timeout_ms`) counts all of it: add files or save items in small portions, note after
each what is done, and let the next request go on from there. What the host computes for the call
meanwhile, such as reading its arguments, is still charged. So each protection still holds:

| Attack | What holds it |
|---|---|
| Computing or sleeping just under the timeout | the budget, as before |
| Waiting on a slow server or a lock, to hold running slots (N4) | a waiting call holds none; 64 waiting places a site, 16 for each class and 8 of those for one plugin, and without one it keeps its slot **and is charged** |
| Anonymous traffic against administrators (T4) | budget, breaker, gate and restriction lanes per class, and turns at the database per class |
| Many calls queued at once (T5) | the plugin's own gate (8 running or waiting, 32 queued, per class), held throughout; the budget is checked after it |
| One plugin's slow store calls against other plugins (forty-ninth review AP1) | turns at the database are shared between plugins: while another waits, nobody is given a second one of a class, nor the last one while a call of another that had a turn goes on, and no plugin holds more than half of all. The time turns are held has an allowance of its own (45 seconds a minute for each turn of the class), which refuses the slow plugin itself |
| Waiting calls that hold every database connection | such host calls take turns, four fifths of `database.max_connections` in all and a quarter of those for each class; one is the administrators' alone. A call that gives up keeps its turn until its statement has ended (AP3), and the database ends it by the call's own time (AP8) |
| One call that waits for ever | its deadline (`plugins.call_timeout_ms`) and 1000 host calls |

**Few connections.** With four there are four turns, one for each class. With three there are two,
one of them the administrators'. With one or two there is a single turn, and administrators are only
next in its queue: give a site with plugins at least three connections. The server says so when it
starts.

**What turns do not bound.** Calls into other packages, entity and content operations, media and
connections with a sign-in may run other plugins' hooks, which would wait for a turn their caller
holds. They take none and are charged as running. The database is told the call's time for them as well, so
a connection they leave behind is free soon after (AP11). A save that is cut off is rolled back whole. The
hooks that run inside keep their own time: a caller with no time left is not put down to them.

**When a call gives up**, its statement goes on until the database ends it, and holds its turn until
then. The database is told how long the call has when its work begins, so that is no later than the
call's time once more (AP8). Then the operation is dropped and its transaction rolled back. What each
database is told: Postgres `statement_timeout` and `lock_timeout`; MariaDB `max_statement_time` and
`innodb_lock_wait_timeout`; MySQL `max_execution_time`, which it knows for `SELECT` only, and
`innodb_lock_wait_timeout`; SQLite its busy timeout, 5 seconds at most, and a question now and then to
a statement at work whether it may go on. Waits for a lock on MySQL and MariaDB are in whole seconds. **On
MySQL a write that computes for long has no limit.** A query that sends rows ends its turn with the
first of them; the driver reads the rest before it uses the connection again.

**So plugins can still delay each other**, and make each other's calls fail. One slow plugin alone does not:
it is never given both turns of a class while another waits or goes on. **Two can**: each holds one, and
with statements of more than a second, calls of a third plugin of the same class that use the store twice
may end `busy` (four of ten did in a test; forty-ninth review AP10, open). An access hook that fails so says
no. Administrators have a turn of their own, and the site's own pages none of this. Keep statements short,
and use the store once where you can.

**A deadline that passes behind other plugins** is answered `busy` and is no fault for the breaker or
probation, if the call waited at least half its time for turns that others held (AP7). Waiting for its
own plugin's calls does not count, nor does a moment behind others before it wastes the rest.

**Memory.** Waiting calls stay in memory: 60 running slots and 64 waiting places are at most 124 calls
of up to `plugins.max_memory_bytes` each, nearly 8 GiB if every one used all of its 64 MiB. That is a
ceiling for attackers, not what pages need; one plugin has at most 8 calls for each class. Sites with
little memory lower `plugins.max_memory_bytes`.

Measured on 22 December 2026 with `crates/corlith-plugin/tests/pieces_rate.rs` (release build, Apple
M1 Max with 10 cores, which other builds kept busy at a load above 100, so take the ratio rather
than the numbers): pieces a second of a package that reads one value, for 8 anonymous visitors at
once over 20 seconds.

| The store answers in | Before (waiting charged) | Now |
|---|---|---|
| 0 ms | 414, then refused | 1217 |
| 5 ms | 111, then refused | 266 |
| 25 ms | 29, then refused | 72 |

With a slow store it is the two turns at the database for each class that set the figure. A plugin
that keeps both busy without a pause for longer than this is refused after 45 seconds, until the
minute is over: at a steady load it gets three quarters of that figure.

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

*busy* covers a full queue and a used-up budget; *timeout* also a call that spent its time waiting
behind other plugins, which is not held against yours; *denied* a delivery the classification or
grant no longer allows. Security-relevant classes always fail closed: a deny or
restriction plugin that is overloaded or broken refuses, it never silently drops out. For
`skip`/`ignore` classes the host answers the bus with the unchanged payload; for the
others it returns the error, which the caller must treat as a refusal.

A *request* that meets *busy* or *suspended* was not carried out at all, and one that meets
*timeout* may be in part. Whoever sent it is told which, on the form with what they filled in or on a
page with status 503 and `Retry-After`, in the administration and on the site.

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
| `entity.<type>.pending_saved` | event | `{entity_type, subtype, id}`: a version of a published item that waits for review was saved. Nothing of what it says, not even its title | React, for example by reading the item with `items::get` in the version the package may see. |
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
`Value`, `json!`, the modules `log`, `kv`, `entity`, `config`, `http`, `store`, `mail`, `jobs`,
`media`, `meta`, `accounts`, and the UI types
`UiDocument`, `UiNode`, `Form`, `FormMethod`, `Input`, `NoticeLevel`, `SelectOption`,
`UI_CONTENT_TYPE`. The crate root also exports `KeyValue` and `FormField`, and re-exports
`serde` and `serde_json`.

### Entry points

```rust
pub trait Plugin: Default {
    fn on_hook(&self, hook: &str, payload: Value) -> Result<Value>;   // default: Ok(payload)
    fn on_request(&self, request: Request) -> Result<Response>;       // default: 404
    fn on_job(&self, name: &str, payload: Value) -> Result<()>;       // queued jobs, schedules
    fn on_action(&self, name: &str, from: CallFrom, payload: Value) -> Result<Value>; // [[actions]]
    fn on_filter(&self, owner: &str, filter: &str, payload: Value) -> Result<Value>;  // [[filter_handlers]]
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
Response::redirect("https://…")   // 303 from a POST route (`redirect:<host>`)
Response::calendar(&calendar)     // Result<Response>: text/calendar, written by the host
Response::feed(&feed)             // Result<Response>: application/rss+xml, written by the host
Response::file(&file)             // Result<Response>: a file of the library (`media:read`)
Response::new(status, content_type, body)
response.saved_as("export.json")  // Result<Response>: JSON, text, CSV or a picture as a download
response.with_status(201).with_header("cache-control", "no-store")
```

The host polices every response:

- Status must be 2xx, 4xx or 5xx (or an empty `304`): no informational statuses, and no
  redirects except an empty `303` answering a `POST`, to a host held as `redirect:<host>`. A UI document keeps its status (`2xx`, `4xx` or `5xx`).
- Only these headers survive: `content-type`, `cache-control`, `content-language`,
  `etag`, `last-modified` (values containing CR, LF or NUL are dropped), each at most
  once: a response repeating one of them (two `content-type`s, say) is refused. No
  cookies, no security-policy overrides.
- Every response is per request, so `cache-control` is always private: `public`,
  `s-maxage` and unknown directives are dropped, `no-store` is kept as is, and a response
  without one gets `private, no-cache`.
- A picture (or sound, film or font) without an `etag` gets one made from its bytes, and a browser
  that has it is answered `304`: your route still runs, but nothing is sent. Say
  `cache-control: max-age=…` when the address keeps its meaning for that long, and the browser does
  not even ask.
- One client may ask for 120 pages of plugins a minute. A public route that answers with pictures,
  sound, films or fonts a browser may keep (not `no-store`) has a limit of its own instead, 1200 a
  minute; whatever else such a route answers, a page or a 404 too, counts as a page,
  and after 120 such answers in a minute the client's next requests are refused before your code runs.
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
`Error::NOT_FOUND`, `Error::PLUGIN`, `Error::CONFLICT`, `Error::LIMIT`, `Error::TOO_LARGE`,
`Error::UNAVAILABLE` and helpers `Error::new(code, message)`,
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
this). The host draws it, in the administration or in the site's theme; all text is plain text and
is escaped.

Document: `{ "version": 1, "title": "...", "body": [node...] }`. `version` must be `1`
(`UI_VERSION`); `body` defaults to empty. Unknown fields are refused everywhere.

Nodes are tagged with `"type"`:

| `type` | Fields | Builder |
| --- | --- | --- |
| `heading` | `level` (1–6), `text` | `UiNode::heading(level, text)` |
| `text` | `text` | `UiNode::text(text)` |
| `key_value` | `items`: `[{ "key", "value" }]` | `UiNode::key_value([(k, v), ...])` |
| `table` | `columns`: `[string]`, `rows`: `[[string]]`; every row has exactly one cell per column; a cell that is a moment as records keep it (`2026-12-22T23:27:00Z`, nothing else in it) is shown on the site's clock (each reader's own until the site has a time zone) in the page's language, and so is a value of `key_value` | `UiNode::table(columns, rows)` |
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

Since interface 0.3 the format also has the nodes and inputs below. Their fields are described where
they are defined, `sdk/corlith-plugin-sdk/src/ui.rs`; `examples/plugins/fairs` uses every one
(`/plugins/fairs/showcase` and `/plugins/fairs/larger`).

- Nodes: `image`, `gallery`, `rich_text`, `button`, `badge`, `rating`, `progress`, `chart`,
  `list`, `columns`, `tabs`, `accordion`, `calendar`, `map_link`, `empty`, `pagination`, `video`,
  `countdown`, `copy`, `popup`, `bar`, `steps`; `table` takes `sortable`, `filterable`,
  `actions` and `bulk`.
  `rich_text` takes HTML and shows what the site's text format `basic` keeps of it. In a `thread`
  its links to other sites are marked as a visitor's (`nofollow ugc`), so put there what people wrote.
- A form with `"quiet": true` has a plain button: for what takes something back.
- `icon`: one of the site's own icons. `icon` (its name), `text` (words beside it) or `label` (what it
  says to those who cannot see it; with neither it is decoration), `size` (`small`, `medium`,
  `large`). It has the colour of the words. A name not listed here is refused; a setting of type
  `icon` lets an administrator choose one. There are no marks of brands: write a network's name beside
  a neutral icon. The names, which are only ever added to (`ui::ICONS`):
  `arrow_down`, `arrow_left`, `arrow_right`, `arrow_up`, `bell`, `book`, `bookmark`, `calendar`,
  `camera`, `card`, `cart`, `chat`, `check`, `chevron_down`, `chevron_left`, `chevron_right`,
  `chevron_up`, `clock`, `copy`, `cross`, `download`, `edit`, `external`, `eye`, `file`, `flag`,
  `folder`, `gift`, `globe`, `grid`, `heart`, `home`, `image`, `information`, `key`, `leaf`,
  `link`, `list`, `lock`, `mail`, `map`, `menu`, `microphone`, `minus`, `music`, `pause`, `phone`,
  `pin`, `play`, `plus`, `print`, `question`, `quote`, `search`, `send`, `share`, `shield`,
  `sliders`, `star`, `sun`, `tag`, `thumb_up`, `truck`, `user`, `users`, `video`, `warning`.
- `links`: links and buttons side by side, each at least 44 px high and wide; they wrap. `label` (what
  they are, read out: "Share this page"), `links` (1 to 50: `text`, `href` as a `link`'s, optional
  `icon`, `icon_only` to show the icon alone while `text` is read out, `button` with a style to draw
  it as a button, `current`) and `stacked` (one below the other).
- `link`, `button` and `links` also take `tel:` (an optional `+`, 2 to 15 digits, `-` between them) and
  `mailto:` with one address and at most a `subject` and a `body`, percent-encoded
  (`ui::percent_encode`); without an address the reader chooses whom to write to. Everything else,
  such as `cc`, further recipients or a line break in the subject, is refused (`ui::check_contact`).
- `person`: who somebody is, as a card like a `quote`'s but without a quotation: `name`, `href` (where
  the name leads), `role`, `text` (a few words, plain), `picture` (a round portrait; no `caption`) and
  `links` (as in `links`, up to 50). Only the name is needed; what is left out leaves no room.
- `quote`: what a person said. `text` (required, no quotation marks of your own), `title`, `name`,
  `detail` (one line each, such as a company), `href` (checked as a `link`'s; on the first line of
  `detail`, or the name), `source` (such as "Shortened" or "Translated"), `picture` (a small round
  portrait; leave `alt` empty; no `caption`) and `rating` (1 to 5). Every field is text. It is drawn
  as a `figure` with a `blockquote` and a `figcaption`, as a card of the theme's surface; cards side
  by side in `columns` are equally high. Allowed in public documents, pieces and the
  administration. It writes no structured data: search engines do not accept a site's own
  testimonials as review stars.
  A `bar` has a `tone`: `accent` (the default), `surface` or `plain`, each a pair of colours the
  theme is checked for. A piece or zone holding only bars has no panel or padding round them.
- `thread`: what people wrote to each other, such as comments or the messages of a request. `label`
  (what the list is) and `entries`, each with `name`, `href` (where the name leads), `time` (`at`;
  `show`: `date_time`, `date` or `relative`; `href`: the entry's own address), one small `mark`
  ("Team"), `detail` (one line, such as "Answer to Ann"), `picture` (a small round portrait),
  `children` (what was written: any nodes), `actions` (quiet buttons on one line: `button`, or a
  `form` whose fields are all hidden), `opened` (what an action opened, below the actions),
  `answers` (entries again, at most 8 levels) and `rest` (after the answers, a link to those not
  shown). It is drawn as a list with a list of answers in each entry. Answers are set in by two
  levels, on a narrow screen by one, and deeper ones stay there: say in `detail` whom they answer.
  The page writes the time in its language. Allowed in public documents, pieces and the
  administration.
- `slides`, `pdf`, `audio`, `compare` (two pictures and a slider), `map` (the places in relation to each other and
  as a list; no map tiles yet), `floating` (a corner of the window), `schedule` (day, week,
  month, list or timeline; `moves` names the route that moves an entry), `grid` (a table to edit,
  read back with `Grid::read`), `pictures` (grid, justified, masonry or single).
  Slides, compared pictures, countdowns, the large view and what floats are drawn with the Page
  Designer's own components, fetched only by pages that have them. Their choices are closed:
  `slides` takes `across` (1 to 6 beside one another, at most two on a tablet and one on a phone),
  `stops` (at the last one), `words_below` (below the picture on a phone), and per slide `href` and
  `seconds`; `pictures` takes `columns` (1 to 8, at most three on a tablet and two on a phone),
  `shape` (`own`, `square`, `landscape` for 4:3, `wide` for 3:2), `caption_place` (`below`, `over`,
  `none`) and `links` (one for each picture, in their order; an empty one opens it large);
  `compare` takes `start` (per cent) and `upright`; `floating` takes `distance` (`near`, `usual`,
  `far`), `screens` (`all`, `phones`, `not_phones`) and `button`: `text`, `icon` (a name of the
  host's set), `round`, and either `href` or the `children` as the window it opens beside itself.
- `list` with `"style": "row"` and a `label` puts links side by side, for the sections of a package
  (`UiNode::sections`). They stay links in a `nav`. `current` on an item marks the page one is on.
- An action of a table: `more` puts it behind the row's one button "More" (without scripts it stands with
  the others). `danger` is for what cannot be taken back: the button in the row looks like the others,
  the host always asks first (`confirm` gives it the words), and there the button is red, with a way back
  beside it. `chosen` in `bulk` names the rows that are ticked when the page is drawn, so that they stay
  ticked after "Up".
- A `GET` form with `compact` is a row of filters. With `more_after: 3` the fields after the third are
  behind "More filters", which is open while one of them is in use; none of those can be required. See
  `examples/plugins/fairs/src/desk.rs`.
- `region`, `updates` and `piece`: see "Updating part of a page" and
  ["Working with other packages"](manifest.md#working-with-other-packages).
- `video` takes `captions` (`language`, `label`, `src`: a WebVTT file of the site). A video with speech
  needs them. A film at YouTube or Vimeo (`src`: its address as people copy it) plays in the page after
  a press once an administrator has allowed the service under Media; the host shows beside it which
  service is contacted. Otherwise, and at any other host, it is a link. A package does nothing for it
  and cannot allow it. Give a `poster` of the site: nothing is fetched from the service before the press.
- `pdf` is offered to be saved, never opened in the page: a browser's viewer would run what the file
  holds.
- Without scripts, slides are a row to be scrolled, pictures lie below each other, the compared
  pictures side by side, a floating node stays in its place (a button as something to unfold), an entry is moved with its own small form, and an `updates` form
  leads to its answer as a page of its own.
- Inputs: `date`, `time`, `datetime`, `file`, `radio`, `checkboxes`, `rating`, `tel`,
  `password`, `signature`, `item`, `repeat`, `range`, `colour`, `masked`, and in the administration
  `account` and `connection`. Any field may have a `placeholder`.
- A feed may carry `podcast` (`services::Podcast`), written into the channel for podcast
  directories: the show's `link` and `image` (paths of this site, written with its address),
  `language`, `author`, `copyright`, `explicit`, `order` (episodic or serial), up to three
  `categories` from Apple's list (`services::PODCAST_CATEGORIES`, as of its revision of August
  2019) and an `owner` with name and e-mail address, which everybody who reads the feed can see.
  Every part may be left out, and a feed without `podcast` is written as before. An item's
  `guid` is made of the entry's `id` alone, so give an id that never changes.
- A feed's entry may have an `enclosure` (a podcast episode); `Head` also takes a `social_card`,
  further `robots` limits, `previous` and `next`.
- Forms: `show_if` on a field, `steps`, `totals`. What a browser hides or adds up proves nothing:
  check a submitted form again (`Form::total` computes a total).

**Everything works without scripts.** Then every step and every conditional field is shown (the
latter marked as only needed if it applies), tabs lie under each other, a popup opened by a click is
a disclosure and one that opens by itself is not there, a table cannot be sorted or filtered, and a
repeated field offers three entries, of which empty ones do not count. Names an entry does not have, and
fields in it that are not shown, are left out as they are in the form.

**Files and the challenge.** With the capability `uploads`, a file sent with a form waits in the
package's holding area and the field's value is its id (`uploads::info`, `uploads::read`); without it the
file comes with the request. Either way the host reads what the file is from its content, like the media
library: a file that is not what its name says, a page, a script or a program is refused with a message.
A `POST` route with `challenge = true` is reached only by a form whose
question was answered; a button of a row asks it on a page of its own. After anything wrong with the form
the visitor finds what was typed again, but must choose the file again. A form with a challenge inside an
`updates` node leads to a page of its own. The challenge gets harder for a client that sends often only if
the package has `client:signals`: without it nothing is counted. An administration route answers with `Response::file` and the
id to have the file saved.

**What a sent picture still says.** Every file sent with a package's form, by a visitor or in the
administration, goes through this before the package, a mail or the holding area gets it:

| Kind | What the host does |
|---|---|
| JPEG, PNG, WebP, GIF | Written anew, upright: without place, camera, time, comments, XMP, IPTC and the small picture inside. The colour profile stays. Of an animation only the first picture stays. What cannot be read as such a picture is refused. |
| HEIC, AVIF, TIFF, BMP and other pictures | Refused: the host does not read them. Ask for JPEG. |
| SVG | Not cleaned. Refused if it holds a script or anything else that acts; its title, description and comments stay. |
| PDF, Office and OpenDocument files, ZIP | Not cleaned: author, dates and the metadata of pictures inside stay. |
| MP4, WebM, MP3, Ogg, WAV | Not cleaned: a film of a telephone may say where it was taken. |
| Plain text, CSV | As sent. |

So say in a package that photographs lose their place, never that files do. A picture's size may differ
from what was sent; one that is then larger than its field allows is refused. The host makes no small copy of a held
file: promote it (`private`, if it is not for everybody) and `media::read` gives it scaled.

**What the host does with a form.** It is drawn with a *ticket*, which holds the form as the plugin
gave it. When it is sent back, the host checks it against the ticket before the plugin is asked:
required fields, choices, limits, file types and sizes, and `show_if` (what a condition hides is
dropped, whatever the browser sent). Hidden fields get the plugin's own value back, not the
browser's. A field the form does not have is dropped. **A body without a ticket is refused**, in the
administration too, so send there only what the host drew. On the site the host also adds a field people
do not see, which programs fill in, and refuses an answer that comes back within two seconds. The
plugin gets `application/x-www-form-urlencoded`, or `multipart/form-data` when files were sent.
Totals are for the reader: compute what is charged with `Form::total`. An `Error::invalid` is shown
on the form, with what was filled in.
A form whose fields are all hidden is a button and may be pressed at once: it must be harmless when
pressed at once and twice, and what costs money or cannot be undone needs a page of its own. A
ticket is no proof of "once": it opens as often as it is sent, for 48 hours. What must happen once
needs a unique key of the package's own.

**Once, though it is sent twice.** A double click sends a form twice, and a form in a kept piece is the
same for everybody, so it cannot carry a key of yours. `request.drawn()` names the drawing that was sent:
new each time the host draws the form or button, the same when that drawing is sent again (also after
"back"), nothing about the visitor, and not theirs to choose. Use it as the id of a record for whatever
must happen once:

```rust
let drawn = request.drawn().ok_or_else(|| Error::invalid("please open the form again"))?;
match store::replace("signups", drawn, &signup, ABSENT) {
    Ok(_) => mail::send(&receipt(&signup)).map(drop)?,
    // The same drawing again: it is done already, so thank them again.
    Err(error) if error.code == Error::CONFLICT => {}
    Err(error) => return Err(error),
}
```

It is no key for what must happen once *for a person*: whoever opens the page again gets a new one.

**How large a body may be.** The host reads a body only once the route is known, takes the method and
lets the visitor in: none on `GET` and `HEAD`, 512 KiB of JSON, 8 MiB of a form with files (less if the
site takes less), 2 MiB of anything else and of a form's fields, 1 MiB for a webhook. JSON reaches a
package as the form it stands for, with at most 5,000 values. What all are sending at once has a bound too: 16 MiB for
visitors and webhooks together, 8 MiB for people with an account, 8 MiB for those who may open the
administration, and 12 MiB for each sender (half of a share for a network of visitors). Whoever finds no room waits up to ten seconds, and is then
answered `503` with `Retry-After`. A body that stops
arriving is answered `408`: after five seconds of nothing, or on average over half a minute (4 KiB a
second) for whoever is signed in or sends a form the site drew. While others wait for room, a slow one gives its place up.

An action with `confirm` is asked about on a page of its own before the plugin hears of it.

### How a form is drawn

A package says what a form needs, in names; the host draws it, and no name is a style or a class.
`examples/plugins/fairs/src/signing.rs` uses all of this (`/plugins/fairs/looks`).

`layout` on a field:

| Key | Names | What it does |
| --- | --- | --- |
| `width` | `whole`, `half`, `third`, `two_thirds` | Its share of the row (`FormField::width`). On a narrow page every field has a row of its own. |
| `size` | `full`, `medium`, `small` | How wide the box is within that share. |
| `arrange` | `list`, `inline`, `two`, `three` | How the options of `radio` and `checkboxes` stand. |
| `label_hidden` | `true` | The label is read out and not shown (`FormField::hide_label`). A placeholder, a description or the options must then say in sight what goes in; not for a `checkbox`. Where a look puts the labels beside the boxes, it is shown. |

`look` on a form is a `FormLook` (`Form::look`). What is left out is as the site's theme has it:

| Part | Names |
| --- | --- |
| `colours` | `page`, `surface`, `accent`, `reversed` |
| `boxes` | `outlined`, `filled`, `underlined` |
| `corners` | `theme`, `square`, `rounded`, `round` |
| `spacing` | `normal`, `tight`, `loose` |
| `labels` | `above`, `beside` |
| `controls` | `medium`, `small`, `large` |
| `button` | `filled`, `outlined` |
| `button_place` | `start`, `centre`, `end`, `whole` |
| `frame` | `none`, `line` |

The colours are pairs of the theme that carry text, which the site holds to WCAG 2.2 AA whenever a theme
or its settings are saved. So there is no colour to type, and a look stays readable when the theme
changes. `FormLook::modern()` and `FormLook::classic()` are two to begin with.

**One look for each place.** Give a piece a setting of the type `look`, and read it with
`FormLook::from_code`. Whoever places the piece chooses the parts from lists, copies the look as one line
of text (`colours=accent;corners=round`) into another form, or takes it back to the theme's. A package's
own editor can do the same with `FormLook::parts`, `choose` and `code`.

Where fields stand side by side, descriptions go below the boxes, so that labels and boxes are level.
With `labels` `beside`, every field has a row of its own, and its width is that of the box; on a narrow page
the labels are above.

A compact form (the filters of a list) takes neither widths nor a look.

### What an input can be beside its kind

These are on the field (`FormField`), not on its `input`. `/plugins/fairs/inputs` shows them all.

| Key | For | What it does |
| --- | --- | --- |
| `step` | `number` | The value goes up in steps from `min` (or 0). Checked again when the form is sent. |
| `readonly` | text, email, address, number, date, time and masked inputs | Shown with its own value and not to be changed. **What the browser sends for it is never read**: your package gets the value the form was drawn with. The same holds for `hidden`, also inside a `repeat`. **Not in a GET form**: what it sends is in the address, where anybody changes it. `readonly` is refused there, and `hidden` only carries the state of the page (a sort order, a filter). |
| `searchable` | `select` | Finds an option by typing. Without scripts it is an ordinary select. |
| `marks` | `radio`, `checkboxes` | A `picture` of the site or an `icon` by name beside an option, by the option's value. The label stays the option's name. |
| `links` | any description, and the label of a `checkbox` | Words of the text that lead somewhere (`FormField::link`). They open in a new tab, and say so, because what is typed would be lost. Checked like every other link. |
| `count` | `text`, `textarea` | How many characters are written, of how many a `text` takes. Read out after a pause. |
| `suggest` | `email` | Offers the likely address for a mistyped one (`gmial.com`). Nothing changes until the visitor takes it, and the address is looked at in the browser only. |

**A fixed value is not a fact.** `readonly` and `hidden` say what the form was drawn with, which may be hours
ago. Before you charge a price, grant a right or change a record, look it up again: use the value to find
the record, never as the price or the right itself.

`FormField::note(name, text)` puts words between two fields. Nothing is sent for it.

A form that asks for a password, a PIN, a token, card details or another secret is not shown: a
notice stands in its place, the rest of the page stays, and the log names the fields. A field is
judged by its `name`, `label`, `placeholder` and `description`, and by what it is: a `password`
input always asks for one, a `checkbox` or `hidden` one never does, and a `select`, `radio` or
`checkboxes` may speak of cookies, sessions and credit cards ("Cookie banner"). A description under
a label in sight may name an API key, in the administration also cookies, sessions and tokens.
"Session" alone is no secret ("Which session do you want to attend?"), but near cookie, id, key,
token, code, log-in or sign-in it is. Only words count, not what the sentence means: a description
"We never ask for your password" hides the form, so say that beside the form. Text beside or above a
form is not judged: nothing stops a plugin from asking there for a password in a field called
"Answer", so a plugin's own pages deserve the trust its publisher does. Keys your plugin needs
belong in a `secret` setting.

**The confirmation.** Put what a form is answered with in an `answer` node. The focus goes to it, on a page
of its own and in a region alike, so that nobody has to look for it. With `focus: false` the focus stays
and the answer is announced. Someone who is typing is never interrupted.

### Pages for visitors

A route with `audience = "public"` is drawn in the site's theme for everyone. With
`mount = "/events/{slug}"` a `GET` route also answers there; an administrator can change that under
*Addresses, Plugins' pages*, so link with the plugin's own address (`event/spring-fair`) and let the
host write the site's. The site's own pages win over a plugin's. One client may ask for 120 pages
and send 20 forms a minute. A `POST` route may answer with `Response::redirect` to a host the plugin
holds `redirect:<host>` for: the visitor sees a short page that leads on. `webhook = true` routes
take 300 calls a minute and answer a status and a short text.

### Pieces and the page cache

The reply to `<id>.piece` is a document (or, as before 0.3, a list of links). Pages stay cached with
a plugin installed: a piece with `cache = "page"` is kept for visitors who are not signed in until
the plugin writes something, and one with `cache = "none"` is asked for on every view. What it hears
is `visitors::PieceAsked`: `page.item` and `page.term` name the item or term whose page it is on, for
`items::get`. There is none on other pages, on error pages and behind a preview link, so do without. With `outline = true` in the manifest `page.outline` holds the headings of its body in
order; a link to `#` and the `anchor` of one leads there. An anchor stays as long as the words of its
heading do.
One with `cache = "none"` may ask about its visitor (`visitor::is_remembered`, `visitor::guest`,
`items::viewable`), as while a `GET` is answered: it sets no cookie.
While an access hook is installed, a piece that may read visible content or ask another package is
asked for on every view, whatever its `cache` says. A
`page.props` hook runs around the kept page for every response, so it keeps the cache on. A `load`,
`present`, `restrict_query`, `view_fields`, access or `menu_link.*` hook still turns the cache off for
the whole site.

An administration page refuses every form that asks for a password, whatever the input is called.

Limits:

- Serialized document at most 256 KiB.
- Containers nest at most 8 levels deep (the top-level body counts as level 1).
- At most 5,000 elements in total, counting every node plus table header and body cells,
  key/value items, form fields and select options.
- Every single text value (title, text, cells, keys, labels, option values, field values)
  at most 10,000 bytes.
- `href` and `action` at most 2,048 bytes.

Form, row and bulk actions must stay inside the plugin's mount. Links and pictures may also be
paths elsewhere on the same site (`/about`), and `link`, `map_link` and `video` may name another
site over `https`. Inside the mount, accepted: a relative reference
such as `items/42`, `items/42?page=2`, `?page=2`, `#top` or `""`, resolved against the
mount (not against the current page), or an absolute path starting with `/plugins/<id>/`.
Path segments may contain only ASCII letters, digits, `-`, `_`, `.` and `~`. Refused:
other schemes (`javascript:`, `http:`), user info and ports, `//host`, an action to any other
absolute path (`/admin`), empty, `.` or `..` segments, percent-encoding in the path, backslashes, whitespace and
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
api_version = "0.3"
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

Refuses a package that takes data from people and does not say whom its records are about
(`personal`, `personal_id`, `personal_by_hook` or `not_personal`), that says `personal_by_hook` without both hooks, or that has only one of the two hooks for a person's
data.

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

### Being found: catalogues

A site's administrators find plugins in a catalogue (**Plugins > Browse plugins**). Whoever runs one lists
your signed package with a page about it; how is in
[Running a catalogue](../guide/running-a-catalogue.md). For you as an author this means:

- Sign with `--key`: an unsigned package, or one whose signature carries no date, is not listed.
- A version is published once. Any change needs a higher version.
- Say what is new in each version, and whether it closes a security hole. Sites count those apart.
- `dependencies` and `optional_dependencies` in `plugin.toml` are shown before Install, with a link to each.
- What the plugin asks for is read from `plugin.toml` and shown in the words of the consent screen.
- Tell whoever runs the catalogue which Corlith a version needs, if it uses something newer than the interface: the
  manifest has no place for that. Sites with an older one are not offered it, and a file uploaded there by hand is
  refused or falls short, depending on what it uses.
- To take a version back, tell whoever runs the catalogue why. Sites that have it are told the reason.

### `corlith plugin install <ID or FILE>`

`<ID>` names a plugin of the catalogue the site browses; a file name ends in `.tar.gz` or contains `/`.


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

### `corlith plugin search [WORDS]... [--look]`, `corlith plugin outdated [--look]`, `corlith plugin update <ID>`

What Plugins > Browse does in the admin. `search` lists the plugins of the site's catalogue whose
name or description holds the words (none: all). `outdated` lists the installed plugins with a newer
version, and those whose version was withdrawn. `update` fetches the newest version of one; it goes
through the same checks as an uploaded file. `--look` fetches the list first: the server then asks
the address in `plugins.catalogue.address`, which sees the server's address.

### `corlith plugin catalogue build|renew|check|appoint`

For whoever publishes a catalogue of their own: `docs/guide/running-a-catalogue.md`.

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

1. **Test the plugin natively.** On your normal target the SDK's host functions talk to an
   in-memory host, `corlith_plugin_sdk::mock`, so plain `cargo test` runs the whole plugin and a
   coverage tool measures it. It checks calls as the real host does.

   ```rust,ignore
   let host = MockHost::install();              // one per test (it belongs to the thread)
   host.grant_only(&["records"]).collection("orders", orders());
   let reply = TestRequest::new("POST", "orders", &[]).body("name=Ada").send::<Shop>()?;
   host.run_jobs::<Shop>(10)?;                  // what it queued
   assert_eq!(host.services().outbox.len(), 1); // what it mailed
   ```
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

### Checking a plugin

`cargo xtask package <folder>`, run in a checkout of Corlith, checks and packs one plugin, wherever
its folder is:

```sh
cargo xtask package ../my-plugins/hours
```

It checks the format (`cargo fmt`) and the lints (`clippy`, for the tests and for WebAssembly), runs the unit tests and measures how much of
`src/` they run (90 % is needed), builds the component, signs it with a key made for the run, packs it and
verifies the archive, `target/packages/<id>/<id>.tar.gz`. It goes on after a failure, and writes what it found to
`results.json` in the folder. Two more checks run where the plugin has them, and are `none` in the results
where it does not:

- `journey.spec.ts`: a Playwright test on a new site with nothing but this plugin (`E2E_BASE_URL`,
  `E2E_ADMIN_PASSWORD`; the account is `admin`). It needs a `playwright.config.ts` in the folder that holds the
  plugin's, and `npm ci` done in Corlith's `frontend/`, to whose modules a link is made there.
- `tests/host.rs`: with `--host-tests <folder>`, the folder of a crate of yours that depends on Corlith's
  crates and has a `[[test]]` named like the plugin.

The results name by a digest the sources they are of: the plugin's folder, the interface, and the crate `kit/` beside
the plugin, if there is one, for what several plugins of yours share. `--results` says whether they still hold, without running
anything. The key is of this run only: sign what you publish with your own, as described under
[Packaging and signing](#packaging-and-signing).

It needs `rustup target add wasm32-wasip2`, `cargo install cargo-llvm-cov` and `rustup component add
llvm-tools`; what is missing is a failure, never skipped.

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
