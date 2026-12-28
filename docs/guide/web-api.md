# The web API

Corlith has a versioned HTTP API under `/api/v1/…` through which programs — and AI agents —
read and write the site. It is a plain REST design with JSON bodies. It runs every read and
write through the same services as the admin interface, so it has **exactly the admin's
access rules**: nothing the admin would refuse, hide or check is skipped here.

This guide was written from the code (`crates/corlith-api`, `crates/corlith-kernel/src/api`,
`crates/corlith-kernel/src/governance/api_tokens.rs`). The machine-readable description is
`GET /api/v1/openapi.json`, generated from the same operation table the routes are built from.

> Status: written, awaiting independent verification (see `docs/ROADMAP.md`).

## Turning it on

The API is **off by default**: it is a second way into the site, so a site opens it
deliberately. In `corlith.toml`:

```toml
[api]
enabled = true
# Origins whose pages may call the API from a browser with a token (default: none).
cors_origins = ["https://app.example.org"]
# Requests per minute per token or signed-in account, and per client address (per process).
requests_per_minute = 600
client_requests_per_minute = 1200
# Largest request body the API reads, in bytes.
max_body_bytes = 1048576
```

At 16 MiB or more, somebody who may save content can store a document that `corlith backup create`
refuses: one of very many short values, which takes more than about 512 MiB of memory once it is read.
The backup then stops and names the row.

or `CORLITH_API__ENABLED=true` in the environment. While it is off every `/api/…` request
answers `404` with the code `api_disabled`. Tokens can be made either way.

## Authenticating

### API tokens

A token looks like `crlt_3f9a1c2b0d4e_<64 hex digits>`. The part up to the second `_`
(`crlt_3f9a1c2b0d4e`) is its **prefix**: it names the token in lists and the audit log and
is not secret. Send the whole token as a bearer token:

```sh
curl -H "Authorization: Bearer $CORLITH_TOKEN" https://site.example/api/v1/me
```

Make one:

- in the admin: **API tokens** behind your name (`/admin/account/tokens`), for your own account. You need the
  permission *Use API tokens* (`api.tokens.own`) and must enter your password again. The token
  is shown **once**, in the answer to the request that made it;
- on the command line, for any account (as the operator):

  ```sh
  corlith api token create --user alice --name "CI deploy" --expires-in-days 30 \
      --scope content.view_published --scope content.article.create
  corlith api token list --user alice
  corlith api token revoke crlt_3f9a1c2b0d4e
  ```

What a token may do:

- **Never more than its owner.** Every request resolves the owner's permissions as they are
  at that moment: a role that loses a permission, an account that is blocked, deleted or not
  confirmed takes effect on the next request.
- **Scope.** A token may be narrowed to a list of permissions (each one the owner holds when
  the token is made). A scope entry the owner later loses grants nothing.
- **Never the administrator flag.** An administrator's unscoped token holds every declared
  permission explicitly, but is not an "administrator": a token never reaches the authority
  gate with an administrator's authority. The API has no operation that changes accounts,
  roles, permissions, plugins or configuration, and no operation that makes tokens (a token
  cannot mint tokens).
- **Expiry.** Every token expires: 90 days unless you choose, at most 365.
- **Credentials follow the account.** A new password or address, a new status (blocked, even
  if unblocked later) or new roles end every API token of the account, as they end its
  sessions. Make a new token afterwards.
- **Revoking** stops a token at once. The owner may revoke their own tokens (in the admin,
  with `DELETE /api/v1/tokens/current`, or the CLI); others' need the restricted *Administer
  API tokens* (`api.tokens.administer`) or the command line.

Tokens are stored only as a keyed digest (HMAC-SHA256 under a random per-site key kept in the
site's key/value store); a presented token is compared with it in constant time. Making and
revoking a token are audited (`api.token.create`, `api.token.revoke`), never with the secret.
Any credential that does not verify — unknown, malformed, wrong secret, expired, revoked,
blocked owner — gets the same `401 unauthenticated`.

### The session cookie

From the site's own pages, a signed-in browser may call the API with its session cookie.
Reads need nothing more. **Writes** (`POST`, `PATCH`, `DELETE`) need the site's CSRF
protection: the `X-XSRF-TOKEN` header with the value of the `XSRF-TOKEN` cookie, and — when
the browser sends one — an `Origin` equal to the site's. Otherwise: `403 csrf_failed`.

When a request sends `Authorization`, the session is not looked at.

### Anonymous

Without credentials the API answers what a visitor who is not signed in may see (published
content, by default). Operations that need an account answer `401`.

## Conventions

- **Errors** are always `{"error": {"code": "…", "message": "…", "fields": {…}}}`
  (`fields` only for `validation_failed`). Branch on `code`, never on `message`:

  | Status | Code | When |
  |---|---|---|
  | 400 | `invalid_body`, `invalid_query`, `invalid_cursor` | not JSON, too deeply nested, unknown member; unknown, repeated or out-of-bounds parameter; a cursor of another query |
  | 401 | `unauthenticated` | no usable credentials |
  | 403 | `forbidden`, `csrf_failed` | not allowed; cookie write without the CSRF token |
  | 404 | `not_found`, `route_not_found`, `api_disabled` | nothing here **or nothing you may see** (the two answers are identical); no such operation; API off |
  | 409 | `conflict`, `idempotency_in_progress` | something references the item; the same `Idempotency-Key` is still running |
  | 412 / 428 | `precondition_failed` / `precondition_required` | stale `If-Match` / an update without `If-Match` |
  | 413 / 415 | `payload_too_large` / `unsupported_media_type` | body over `max_body_bytes`; body not `application/json` |
  | 422 | `validation_failed`, `idempotency_mismatch` | values break a rule; a reused `Idempotency-Key` with another body |
  | 429 | `rate_limited` | over a budget, the token's or the agent's; see `Retry-After` |
  | 500 | `internal` | a fault (detail only in the server's log) |
  | 503 | `maintenance` | the site is in [maintenance mode](command-line.md#corlith-maintenance), for every token; see `Retry-After` |

- **Bodies** are `application/json`, at most `max_body_bytes`, nested at most 32 levels, and
  strict: a member an operation does not take is refused, never ignored. `owner`, `owner_id`,
  `status`, `revision`, `revision_id`, `created_at`, `id` and `type` cannot be set: the
  owner is the creating account, revisions and times are the site's.
- **Caching**: every response is `Cache-Control: no-store` (the description excepted) and
  `Vary: Authorization, Cookie, Origin` (plus `Accept-Language` when that header chose the
  language).
- **Language**: every request has one (see [Languages](#languages)). Messages are written in
  it; codes never change. `Content-Language` names the language of what a response shows: the
  languages of the items, translation or card it carries (an item shown in a fallback or as
  written names that language, not the one asked for; a list may name several, `en, fr`), and
  the request's language for everything else.
- **CORS** is off unless `cors_origins` lists origins. A listed origin gets exactly its own
  origin back, never `*` and never `Access-Control-Allow-Credentials`: a page elsewhere can
  use a token it holds, never a visitor's cookie.
- **Rate limits**: per client address (before anything else) and per token or account; both
  are counted per server process.

## Languages

On a site with several languages, every operation answers in one of them, chosen in order:

1. the `language` query parameter, which every operation takes: the code of one of the site's
   **enabled** languages (`?language=fr`). Anything else — a disabled or unknown language,
   the parameter given twice — is `400 invalid_query` (the message never repeats the value);
2. the language prefix of the address (`/fr/api/v1/…`), when the site uses prefixes;
3. `Accept-Language`, read for every API request whatever the site's pages do: at most 512
   bytes and 16 ranges, quality values honoured, enabled languages only (`fr-CH` finds `fr`);
   a header that names nothing usable leaves the site language. A response the header
   decided says `Vary: Accept-Language`;
4. the site language.

What changes with the language:

- **Items** are shown in their version for it: the item's translation into the language when
  you may view it, else the language's fallbacks (the site's fallback order), else the item as
  written. A translation is never shown more than its item: an unpublished translation, one
  waiting in a review stage, or one whose item you may not view is passed over; fields you
  may not see are left out in every language. Each item says which version it is:

  ```json
  { "id": "0193…", "revision": "0193…", "language": "fr", "languages": ["en", "fr"],
    "translation": { "language": "fr", "revision": "0194…" }, "title": "Bonjour", … }
  ```

  `language` is the version's, `languages` those you may read the item in, `translation` the
  translation shown (`null` for the item as written). `revision` and the `ETag` stay the
  item's: `PATCH` changes the item as written. Conditions and sort orders of a list apply to
  the items as written. A translation's own id is not an item (404): use its item's
  translations below.
- **List cursors** are bound to the language: a `next_cursor` used in another language is
  `invalid_cursor`.
- **Messages** (`error.message`, validation problems) are written in the language;
  `error.code` is the same in every language.
- **Paths**: `paths/resolve` looks up the language's own aliases first (a translation's, only
  for callers who may view that translation), then the site-wide ones, and answers the
  `language` of the version a visit shows.
- **Account cards** (`GET /api/v1/cards/{id}`) are shown in the language where the card has a
  translation, with the same audiences in every language, and say their `language`.

### Translations

An item's translations are sub-resources of the item:

| Operation | Path |
|---|---|
| The translations you may view: `language`, `name`, `published`, `outdated`, `source_language`, `revision`, `editable`, `updated_at` | `GET /api/v1/types/{type}/items/{id}/translations` |
| One translation with its own values | `GET …/translations/{language}` |
| Add (201) or change (200) one | `PUT …/translations/{language}` |
| Delete one (the item stays) | `DELETE …/translations/{language}` |

```sh
# Add the French translation (title required; Idempotency-Key makes a retry safe)
curl -X PUT -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" \
  -H "Idempotency-Key: fr-hello" \
  -d '{"title": "Bonjour", "published": true, "fields": {"summary": "Salut"}}' \
  https://example.org/api/v1/types/article/items/0193…/translations/fr

# Change it: send its ETag as If-Match (fields not named keep their values; for a content
# type with review stages, its stage.latest_revision_id, as for an item)
curl -X PUT -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" \
  -H 'If-Match: "0194…"' -d '{"title": "Bonjour !"}' \
  https://example.org/api/v1/types/article/items/0193…/translations/fr
```

Writes go through the same checks as the admin's translation form: the content type's
`translate_own` or `translate_any` with the language's `language.<code>.translate` (or edit
rights on the item, which also publishing a translation of an unpublished item needs), the
item's own access rules, text formats and files as the author, review stages (a change of a
staged translation is a pending version; `move` makes a move with it). A translation body
takes `title`, `published`, `fields`, `source_language` (when added), `keep_outdated`, `move`
and `note`; a **shared** field (the item's, in every language) or one your entry form does not
offer is `422` by name, never dropped. A token's scope narrows all of it.

A translation you may not view answers like one that does not exist — the same status,
headers and body. Reading or deleting it is `404`. A `PUT` to it is an add, and whether you may
add into that language is decided first, on the item alone: if you may not, the answer is the
same `403` whether a translation is there or not. If you may add, the one thing you can learn
is that the language is taken (`422` on `language`, the same answer whatever that translation
is: published, unpublished or in review), since an item has one translation per language. A
`source_language` you may not view is no source (`422`, as for one the item does not have). A
published translation of a staged item is deleted without a move, as an item is.

The translation list includes translations in configured languages that are not enabled
(they are managed there before the language is turned on), while an item's `languages` names
only the enabled ones it can be read in. Only callers who may write (`admin.access`) can tell a
configured language from an unknown one through these operations.

## Content

Content items are grouped by content type (`article`, `page`, …).

| Operation | Path |
|---|---|
| Content types you may read or write | `GET /api/v1/types` |
| One content type with its fields | `GET /api/v1/types/{type}` |
| List items | `GET /api/v1/types/{type}/items` |
| Create | `POST /api/v1/types/{type}/items` |
| Read | `GET /api/v1/types/{type}/items/{id}` |
| Change | `PATCH /api/v1/types/{type}/items/{id}` |
| Delete | `DELETE /api/v1/types/{type}/items/{id}` |
| History (editors) | `GET /api/v1/types/{type}/items/{id}/revisions` and `…/revisions/{revision}` |

An item:

```json
{
  "id": "0193…",
  "type": "article",
  "revision": "0193…",
  "editable": true,
  "title": "Hello",
  "published": true,
  "owner": "alice",
  "created_at": "2026-12-14T10:00:00Z",
  "updated_at": "2026-12-14T10:00:00Z",
  "fields": {
    "body": { "format": "basic", "rendered": { "safe_html": "<p>Hi</p>" }, "value": "<p>Hi</p>" },
    "rating": 4
  }
}
```

- `editable`: whether you may change it.
- **Formatted text** comes as `{"format", "rendered"}`; `rendered` is the sanitised markup as
  `{"safe_html": "…"}`, the same value the site's pages place. The author's source
  (`"value"`) is included **only when you may edit the item**. To write formatted text, send
  `{"value": "…", "format": "basic"}`; you need the format's permission, as in the content
  form.
- File and image fields hold file ids; `GET /api/v1/files/{id}` gives a file's metadata (if
  you may see the file) and its `url`.

### Listing

```sh
curl -H "Authorization: Bearer $T" \
  "https://site.example/api/v1/types/article/items?where.rating.gte=3&order=updated_at:desc&limit=10&select=title,rating"
```

| Parameter | |
|---|---|
| `limit` | 1–100 (default 20) |
| `cursor` | the previous page's `next_cursor`; keep the other parameters the same |
| `order` | up to 2 of `title`, `created_at`, `updated_at` or a field, each `:asc` or `:desc` (default `created_at:desc`) |
| `select` | members to return (`title`, `published`, `owner`, `created_at`, `updated_at`, field names) |
| `expand` | up to 3 reference fields: the items they point to come back in `expanded` (by id), one level deep, only those you may view |
| `where.<name>.<op>` | up to 8 conditions (below) |

Conditions: `where.title.contains=…`, `where.published.eq=true|false`, `where.owner.eq=me`;
on fields — text, long text, email, URL and list fields: `eq`, `ne`, `in`, `contains`;
integer and decimal: `eq`, `ne`, `in`, `gt`, `gte`, `lt`, `lte`; boolean: `eq`, `ne`; date and
time: `gt`, `gte`, `lt`, `lte` (RFC 3339); reference: `eq`, `ne`, `in` (item ids); any field
`is_null` / `is_not_null` (value `true`). `in` takes up to 50 comma-separated values.
Formatted text, JSON, file and image fields cannot be filtered or sorted on (a formatted
text's source is not shown to everyone, so filtering on it would reveal it).

The answer is `{"items", "total", "next_cursor", "expanded"}`. Every list is restricted **in
the database** to the items you may view, so `total`, filters and sorting can never count or
reveal an item you may not see. A reference field leaves out the items you may not view, here and in
every other answer, as pages do. They still count towards the number of values the field takes, so a
write that is refused for too many tells that the field holds one you may not view, though not which.
Cursors are opaque, bound to their query, and reach at most
10 000 items deep: filter instead of paging further.

### Writing

```sh
# Create (201, Location and ETag headers)
curl -X POST -H "Authorization: Bearer $T" -H "Content-Type: application/json" \
  -H "Idempotency-Key: import-2026-12-14-1" \
  -d '{"title": "Hello", "published": false, "fields": {"rating": 4}}' \
  https://site.example/api/v1/types/article/items

# Change: send the ETag you read as If-Match
curl -X PATCH -H "Authorization: Bearer $T" -H "Content-Type: application/json" \
  -H 'If-Match: "0193a1b2c3d47e8f9a0b1c2d3e4f5a6b"' \
  -d '{"title": "Hello again", "fields": {"rating": null}}' \
  https://site.example/api/v1/types/article/items/0193a1b2-c3d4-7e8f-9a0b-1c2d3e4f5a6b

# Delete (If-Match optional)
curl -X DELETE -H "Authorization: Bearer $T" \
  https://site.example/api/v1/types/article/items/0193a1b2-c3d4-7e8f-9a0b-1c2d3e4f5a6b
```

- Writing needs what the admin's content form needs: `admin.access` (in the token's scope,
  if it has one) besides the content type's own permission; without it `403`. A field the
  content type's field access hides from you cannot be set (`422`), and keeps its value.
- Creates and changes run the content form's pipeline: the same permission checks, the
  `entity.before_save` / `entity.validate` hooks and the plugins subscribed to them, text format
  checks, file usage, alias generation from the content type's pattern, reference integrity.
- `PATCH` changes only what you send; a field set to `null` is emptied. It needs `If-Match`
  with the item's current `ETag` (the revision): without it `428`, with a stale one `412`.
- What you write to a reference field loses no item you may not view: those were not in what you
  read, and each stays where it was. Only a field that takes one item, given another, names that one.
- `published` follows the admin's rule: whoever may edit an item may publish it — except for
  content types with **review stages** (below).
- `Idempotency-Key` (1–64 of letters, digits, `-_.:`) on a create: the same key with the same
  body from the same credential (token, or your session) within 24 hours answers with the
  item the first request created, read again as you may see it now
  (`Idempotent-Replayed: true`), instead of creating again; with another body `422
  idempotency_mismatch`. Keys of one token are not seen by another token of the account.
- An item you may not even see answers `404` to a change, delete or history request — never
  `403`, which would reveal it exists. `403` means you can see it but not change it.

### Review stages

An item of a content type with review stages (see the site builders guide) carries `stage` in
single-item answers: `{set, set_label, stage: {name, label, live}, pending, latest_revision_id,
moves}`. `pending` (the item's **pending version**: a newer version waiting while the published
one stays public, with its revision and stage) is given only to callers who may view the item
unpublished, and `null` for everyone else; `moves` lists the moves you may make now (empty if
you may not edit the item), each with the `version` it acts on (`latest` or `live`), whether it
needs a `note`, and `own_work: true` when you changed the version and someone else must make it.

- Its `published` is decided by its stage: a create with `"published": true`, or a change of
  `published`, is refused (`422`) — make a move instead.
- `PATCH` changes the **latest** version: `If-Match` names `stage.latest_revision_id` (the
  pending revision when there is one). Changing a published item makes a pending version; what
  readers see does not change until a move publishes it.
- A create or change may also name a move: `{"title": …, "move": "submit", "note": "…"}`.
- `POST /api/v1/types/{type}/items/{id}/moves` with `{"move": "<name>", "version":
  "latest"|"live", "note": "…"}` and `If-Match` (the latest revision, or `revision` for the
  published version) makes one move without changing the item, under the admin's checks: the
  move's permission, the stage it starts from, its note and the own-work rule (`403`/`422`).
- The revision list and a revision's values leave out a pending version's revisions for callers
  who may not view the item unpublished; revisions show their `stage` and whether they are the
  `pending` one.

## Listings

A [listing](site-builders.md#listings-saved-queries-over-content) whose definition offers the
web API (*Web API* in its form, `api: true`) is read at `GET /api/v1/listings/{name}/items`;
any other name answers `404 not_found`.

```sh
curl -H "Authorization: Bearer $T" \
  "https://site.example/api/v1/listings/news/items?topic=0193a1b2-c3d4-7e8f-9a0b-1c2d3e4f5a6b&sort=newest"
```

| Parameter | |
|---|---|
| `<filter key>` | a visitor filter the listing declares, by its key, with the value its page takes (text; a number; `true`/`false`; a date `YYYY-MM-DD` or an RFC 3339 time; an id; for a filter of several values, comma-separated, at most 20) |
| `sort` | one of the listing's visitor sort orders, by key (default: the listing's own order) |
| `param` | the value of its address parameter (a term or account id); required when the listing requires one, refused when it has none |
| `cursor` | the previous page's `next_cursor`, with the same other parameters, by the same caller (it is sealed and bound to the listing, the query, `param`, the language and the caller: anything else is `400 invalid_cursor`) |

Anything else — another parameter, `page`, `limit`, a filter or sort the listing does not
declare, a value that does not fit — is refused with `400 invalid_query`, never ignored. The page
size is the listing's.

The answer is `{"listing", "items", "total", "next_cursor"}`, items in the shape of
`/types/{type}/items` (with your field access). The listing runs exactly as its page does for
you: restricted in the database to what you may view, then every item through the same decision
as `GET …/items/{id}` (access hooks included), in the version you see in the request's language.
`total` is `null` while a built-in feature or a plugin decides access on single items of the listing's types
(the database's count could include items it hides); then a page checks at most a few pages'
worth of items, so a page may come back short — follow `next_cursor` while there is one. A
visitor filter on a reference ignores ids of items you may not view (an id of a hidden item
matches nothing, like an unknown one). A term parameter you may not view answers
`404`. Visitor filters and sorts on a field some callers may not see are not offered: naming one
is `400`.

## Search

`GET /api/v1/search?q=…` finds items the way the [search page](site-builders.md#search) does,
for you (your token's or session's principal), in the request's language.

```sh
curl -H "Authorization: Bearer $T" "https://site.example/api/v1/search?q=garden%20tools"
```

| Parameter | |
|---|---|
| `q` | required: what to search for (read up to 200 characters; its words of three or more letters or digits are the terms, at most 8; case and accents do not matter) |
| `type` | only `content` or only `term` items |
| `cursor` | the previous page's `next_cursor`, with the same other parameters |

Anything else is refused with `400 invalid_query`. The answer is
`{"terms", "items", "total", "next_cursor"}`; each item is
`{"id", "entity_type", "subtype", "language", "title", "snippet", "href"}`, where `title` and
`snippet` are lists of `{"text", "mark"}` pieces (plain text; `mark` where it holds a searched
word) and `href` is the item's address for you. Every result passes the same decision as
`GET …/items/{id}`; whether an item matches, its order, its snippet and `total` come only from
text you may see. Searches take from the same per-client and per-account search budget as the
search page (`429 rate_limited` past it), besides the API's own budgets.

## Accounts, menus and paths

| Operation | Path |
|---|---|
| Who you are, what this request may do, the credential used, and the id of your own account card (`card`; `null` without one, or for a token that may not read it) | `GET /api/v1/me` |
| Your API tokens (never their secrets) | `GET /api/v1/tokens` |
| Revoke the token of this request | `DELETE /api/v1/tokens/current` |
| Accounts (`admin.access` and `user.view`; `email` is `null` but for your own account or with `user.administer`; `q` searches names and addresses and needs `user.administer`) | `GET /api/v1/users?q=…` |
| One account (yours, or any with `admin.access` and `user.view`) | `GET /api/v1/users/{id}` |
| An account card as you may see it: `{id, name, public, url, fields}` with the fields of the audiences you reach (your own card, people administrators, or a card the site made public); anything else is 404, alike | `GET /api/v1/cards/{id}` |
| Menus as you see them | `GET /api/v1/menus`, `GET /api/v1/menus/{name}` |
| What a path of the site shows | `GET /api/v1/paths/resolve?path=/about` |
| A file's metadata (for a private file an account card shows, `renditions` are addresses checked on every request instead of signed ones; seen through the card only, `filename` is a neutral name and `created_at` is `null`) | `GET /api/v1/files/{id}` |

An item's `owner` member is the author's username only for callers with `admin.access` and
`user.view` (who see the people list anyway); for everyone else it is the author's byline (a
public account card's display name, while the site shows bylines) or `null`.

`paths/resolve` answers `{"kind": "item", "path", "item", "entity_type", "type", "language"}` for an alias
(`entity_type` is `content` or `term`; `type` is the content type or the term set), or
`{"kind": "redirect", "path", "status", "location"}`; the alias of an item or term you may not
view answers like an unknown path.

## What the API does not do (yet)

See `docs/ROADMAP.md`, "Open items": content types and fields are read-only here, files cannot
be uploaded through the API, there is no API for terms and other entity types, cursors are
positions (not keyset), and rate limits and the last-used time are kept per process.
