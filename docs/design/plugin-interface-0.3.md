# Plugin interface 0.3: what the catalogue needs from the host

The contract for the plugins offered in Plugins > Browse. It extends 0.2 and changes none of its
principles: deny by default, one capability per power, reviewed at install, no HTML or scripts
from plugins, every reply checked by the host, failures as in `FAILURE_TABLE`. 0.1 and 0.2 guests
keep running unchanged; `wit/frozen/plugin@0.2.0.wit` is frozen first.

## Capabilities and imports

| Capability | Host functions | Rules |
|---|---|---|
| `records` | `records-put`, `-get`, `-delete`, `-query`, `-aggregate`, `-increment` | JSON records in collections the manifest declares (`[records.<collection>]` with `indexes = { field = "text|integer|number|boolean|time" }`, optional `unique`, optional `retain_days`, and whom a record is about: `personal`, `personal_id` or the sentence `not_personal`). Own namespace only. Put takes an optional expected version (compare and swap; `conflict`). Query: conditions on indexed fields, sort, cursor, at most 200. Aggregate: count/sum/min/max/avg grouped by indexed fields and time bucket. `-increment` is atomic and takes an optional floor and ceiling (stock, seats). Quotas per plugin. Personal data: `[records.x] personal = "email_field"` joins the site's export and erasure. |
| `mail:send` | `mail-send` | Queued on the site's durable mail queue, the site's sender, suppression list honoured. Text plus a restricted document (heading, text, link, button, image from this site) the host renders to HTML. Hourly quota per plugin. `bulk` messages must carry an unsubscribe route; the host adds `List-Unsubscribe`. |
| `jobs` | `job-enqueue`, `job-cancel` | Export `handle-job(name, payload)`. `[[schedules]] name, every|cron`. Durable, retried, unique keys, per-plugin quota. |
| `visits:read` | event `page.viewed` | Path, referrer host, campaign parameters, device class, language, country if the proxy gives it, and a visitor hash with a salt that is replaced daily and never stored with an address. Bots and signed-in editors are left out. Never an IP address or full user agent. Delivered in batches after the response. |
| `page:head` | hook `page.head` | Reply: typed metadata only (title, description, robots, canonical on this site, Open Graph, verification tokens, JSON-LD as an object the host serialises and escapes). |
| `page:pieces` | hook `<id>.piece` | A `UiDocument` in a zone or as a composition part inside content. `[[pieces]]` declares name, title, settings and `cache = "page" | "none"`. |
| `media:read`, `media:write` | `media-get`, `media-query`, `media-save`, `media-update` | Through the media library: its type checks, limits and private files. |
| `content:meta` | `meta-get`, `meta-set` | Address, page title, description and noindex of an item, and redirects. |
| `redirect:<host>` | response `location` | A POST route may send the visitor to exactly these https hosts (hosted checkout, sign-in providers). |
| `accounts:sign_in` | `account-link` | Sign in or create an account from an identity the host itself verified (OpenID Connect; state, nonce and token checked in the host). Never for an account with an administrative role. |
| `accounts:roles` | `account-grant`, `account-revoke` | Only roles an administrator listed in the plugin's settings, never administrative ones; audited, with an end date. |

`[config.<key>]` gains `type = "secret"` (sealed at rest, never exported or shown again), `choice`,
`text`, `list`. Every plugin gets a generated settings page.

## Routes

`audience = "admin" | "public"`. Public routes are drawn in the site's own theme shell with
server rendering, may take a site path (`mount = "/events"`, an administrator can change it; claimed
like a listing's), and accept anonymous visitors within a per-client rate limit. State-changing
routes keep CSRF protection. `webhook = true` routes take POSTs without CSRF, are rate limited, get the
raw body and the signature headers the manifest names, and may answer only a status and short text.
New reply types: `text/calendar`, `application/rss+xml` (built by the host from typed entries), files.

## UI vocabulary

New nodes: `image` (media library), `gallery` (with a viewer), `rich_text` (site text format, sanitised
by the host), `button`, `badge`, `rating`, `progress`, `chart` (bar, line, share; always with a data
table), `list`, `columns`, `tabs`, `accordion`, `calendar`, `map_link`, `empty`, `pagination`, `video`
(click to load), `countdown`, `copy`, sortable and filterable `table` with row actions and bulk selection.
Containers: `popup` (triggers: delay, scroll, exit, click; frequency cap), `bar` (dismissible), `steps`.
Inputs: `date`, `time`, `datetime`, `file`, `radio`, `checkboxes`, `rating`, `tel`, `password`, `signature`,
`item` (content picker), `repeat`. Form features: `show_if` (declarative conditions the server checks again),
steps, calculated totals, honeypot and time-trap added by the host. Everything works without
JavaScript except where the node's nature needs it, meets WCAG 2.2 AA, and is translatable.

## Page cache

Installing a plugin no longer turns the page cache off. It is bypassed only on pages a
restriction, `load`, `present` or `page.props` subscriber or a `cache = "none"` piece affects. Cached pieces are
tagged by plugin; a records write or settings change evicts that tag.

## Money

Card data never touches the site: checkout happens on the provider's page (`redirect:`), confirmed
by a signed webhook. Amounts are integers in minor units. Every order change is idempotent by the
provider's event id. Refunds need a restricted permission.

## Additions from the checklists

Gaps that more than one group of checklists found, and how the interface closes them.

| Need | Answer |
|---|---|
| Packages working together (tickets on an event, a form in a popup) | `package-call(id, action, payload)`. The callee lists `[[actions]] name, callers = ["tickets"] or "any"`; the caller declares the package as a (optional) dependency and requests `package:call:<id>`. JSON both ways, checked against the callee's declared schema, depth at most 3, never carrying the caller's capabilities. Pieces and composition parts may name another package's piece as a slot. |
| Several records changed together (a seat and its order) | `records-batch`: up to 50 puts, deletes and increments in one transaction, each with its expected version or bounds; all or nothing. |
| Real content (events, products) | `[[content_types]]` in the manifest: subtype, fields, presentation, address pattern. Created through the authority gate on enable, shown on the consent screen, never overwriting a site's own subtype, kept on uninstall. Items are ordinary content, so revisions, translation, search and the sitemap apply. |
| Site facts | `site-info`: name, address, languages, time zone, date format, currency. No capability. |
| Who the visitor is | `visitor:contact`: the signed-in visitor's display name and confirmed address, on that visitor's own request only. |
| Hosts an administrator chooses (webhooks, calendar feeds) | `http:fetch:configured`: only hosts an administrator typed into a setting of type `host`; same address and redirect rules as `http:fetch`. Shown as sensitive. |
| Outside accounts | `connections`: the manifest names an OAuth provider's hosts and scopes; the host runs the flow, seals and renews the tokens, and adds them to requests to those hosts. The plugin never sees a token. |
| Remote pictures | `media-import(url)`: from an allowed host, through the media library's checks, so visitors never contact the other site. |
| Appearance | Setting types `colour` (held to contrast), `size`, `position`, `icon`, `rich_text`; typed values on nodes, compiled to CSS by the host. `popup` and `bar` take position, size, overlay, delay and close options; `floating` places a button in a corner. |
| Where and when to show | Piece conditions: device class, language, term, content type, signed in, date range and weekday hours, referrer, visit count (kept in the browser). |
| Views and clicks of a piece | Event `piece.interacted` (`view`, `click`, `dismiss`, `submit`), counted by the host without identifying the visitor; `visits:read`. |
| Mail results | Event `mail.result` (sent, failed, bounced, complained); optional open and click counting, off by default and stated to the reader; attachments up to 5 MB from the plugin's own files; one-click unsubscribe. |
| Forms and accounts | Events `account.created` and `account.signed_in` (`accounts:observe`, id only); a public form of another package through `package-call`. |
| Search in records | `text` indexes may be declared `searchable`; queries take `matches`. |
| Calendars | `calendar` node: day, week, month, list and timeline; entries with start, end, all day, colour and link; moving an entry is a declared action, also available from the keyboard. |
| Slides | `slides` node: previous, next, pause; no movement under reduced motion. |
| Uploads by visitors | A `file` input on a public form streams to a private holding area outside the media library: size, count and type limits from the form, content checked against its type, bytes per client and per plugin limited, deleted after 24 hours unless the plugin keeps it. Kept files are private, downloaded through an admin route as attachments, and may be promoted with `media:write`. |
| Telling people from bots | `form.challenge`: the host's own checks (honeypot, time, a proof of work, an accessible question). An outside captcha would add another company's script to the page, so it is not offered; those rows are met by this challenge or marked so. |
| Who sent this | `client:signals`: a keyed hash of the address that changes daily, country if known, and submissions in the last hour and day. Address block lists are matched in the host. Never the address itself, except `client:address` (sensitive, shown on the consent screen) for spam services that require it. |
| Returning visitors | A form or poll may ask the host to remember that this browser took part (a signed, first-party cookie, declared to `cookie_consent`). |
| Mail fields | `reply_to` (checked address), up to 10 `cc` and `bcc`, attachments from the holding area. |
| Inputs | `range`, `colour`, `placeholder` text, input masks, and typed appearance settings as above. |
| Checking links anywhere | `links:results`: the core checks every link in published content and menus on its own schedule, under the usual address rules, with a pause per host. A package reads the results (address, where it is used, status, redirect target, time) and may ask for an item to be checked again, never for an address of its own: letting it choose addresses would let it send data out inside them. |
| Beside the content editor | `[[panels]]`: a `UiDocument` in the content form's side column, called with the draft (debounced, `entity:read:<type>`), with actions that propose field values the editor accepts or not. A plugin never saves the draft itself. |
| More page metadata | `page:head` also takes social card type, image and creator, every standard robots value, `prev`/`next`, and alternate languages the core did not set. |
| Text files | `site:files`: `llms.txt`, `ads.txt`, `security.txt`, an IndexNow key file and additions to `robots.txt`, from a fixed list of names, as plain text the administrator can see. |
| Missing pages | Event `page.missing` (path, referrer host), batched and capped; `visits:read`. |
| Dashboard | `[[cards]]`: a small `UiDocument` on the admin dashboard, cached. |
| Links out of admin screens | A `link` in an admin document may go to any `https` address, marked as external, opened without a referrer. |
| Fonts and icons | `[[fonts]]` offered by a package or uploaded through it: font files checked and re-served from the site by the host, never fetched by visitors from elsewhere, chosen in the theme's settings. `[[icons]]`: sets of path data only, drawn by the host; every node with an icon takes one by name. |
| Maps | `map` node: markers, shapes and popups from typed data over tiles the host fetches, caches and serves from the site, from a tile provider the administrator chooses, with its attribution. Keyboard operable, always with a list of the places. |
| Documents, audio and comparison | Nodes `pdf` (viewer drawn from the site's own files), `audio` (player with chapters and speed) and `compare` (two images and a slider that is a real range input). |
| Outside video | `video` shows a picture served by the site; pressing play loads the provider's frame. The page's security policy lists a provider only when an administrator allowed it, from a fixed list. |
| Podcast feeds | Typed feed entries take an enclosure (address, length, type), duration, season, episode and artwork. |
| Visitors without an account | `visitor:guest`: an opaque id for this browser and this package, from a signed first-party cookie set on the first state-changing request, never on a plain view. It ends after 30 days, differs per package unless packages share a declared `guest_scope`, and is moved to the account at sign-in through a declared action. |
| A visitor's own area | `[[account_pages]]`: pages under the site's account address, for the signed-in visitor only; the host passes the account id and refuses anyone else. |
| Files for one person | `file-grant`: a private file for one account or guest, with an end date and a number of downloads; the address is signed, single-purpose and checked by the host on each use. |
| Updating without leaving the page | A `button` or `form` may name the node it replaces with the reply's document (basket count, filters, load more); the same address works as a full page. Changes are announced to screen readers. |
| Shopping and other feeds | XML and CSV feeds from typed rows, serialised by the host, at an address with an optional secret, made by a job when large. |

### Decisions

- **Products and events are content** (`[[content_types]]`): title, text, pictures and categories in core, so
  search, translation, revisions, menus and the sitemap apply. Price, stock, seats and dates that change with orders are
  records keyed by the item's id, because they need atomic changes and must not make revisions.
- **Courses and lessons are records of their package.** A closed lesson then has no way out but the package's own
  routes, each of which asks whether it is open; as content, every listing, search, feed and API answer would have to be
  held back by a hook, and the package could read every draft of the site.
- **Orders, bookings and tickets are records**, never content. An order copies the names, prices and tax it was made with.
- **Card fields and express payment buttons are not offered**: they need a provider's script on the site. The provider's
  own checkout page offers the same methods. Those parity rows are marked so, not counted as built.

### Further additions

| Need | Answer |
|---|---|
| Closing all or part of the site | `site:gate`, one core service that `coming_soon`, `password_pages` and `member_content` share: rules by path, content type and date; who passes (roles, a password checked by the host, a private link); what the others see (a `UiDocument`, status 503, 401 or 403, or the site's own “not found”), what stays open of it, which roles never pass, how long a password lets somebody in, and `Retry-After`. Sign-in, the admin and health checks can never be closed. Rules combine to the strictest. A password is stored only as a hash, tries are limited, and a wrong one is never logged. |
| Look of the sign-in pages | `[[sign_in_style]]`: typed appearance settings, a logo, a background and plain text around the form. The form, its messages and its links stay the core's, and nothing may cover them. |
| Large menus | Hook `<id>.menu_panel`: a `UiDocument` shown under a top-level menu item the administrator picked, opened by click and keyboard. Menu items the visitor may not see are left out by the host. |
| Consent choices | `consent`: the host keeps the visitor's choice by category in a first-party cookie, exposes it to pieces that load outside content (`video`, `map`, embeds), and refuses to load them before it is given. A dated, anonymous proof goes to records. |
| Writing to people the plugin may not know | `mail-send` takes `account:<id>` or `role:<name>` as a recipient. The host resolves the addresses, sends each person their own message, and never returns an address or a count per person to the plugin. |
| Who made a change | Entity events carry `actor`: an account id, `system`, or the package's id; the name only with `visitor:read`. |
| What visitors search for | Event `search.performed` (the words, number of results, page of results, language) and `search.chosen` (which result), batched, without a visitor's identity; words that look like an address, a card or a phone number are left out. `visits:read`. |
| Short links to other sites | A record of type `short_link`: a path on this site to an address an administrator typed, served by the core's redirects with its status code and `rel` rules; `link.followed` events (link, referrer host, campaign, device class). A plugin cannot make one from a visitor's input. |
| Events on a page | `[[measures]]`: link clicks by pattern, downloads, outside links, form submissions, scroll depth and time on page, counted by the site's own script and delivered in batches; nothing else about the page is read. |
| More about a visit | `page.viewed` also has the time to the minute, browser and system family, and is sent for cached pages too. It is not sent when the browser asks not to be tracked and the administrator chose to honour that, or when `consent` says no. |
| Showing a draft to someone without an account | `preview-link(item, until)`: the core's own preview behind a signed address that ends, can be withdrawn, shows only that item's latest version (one never published, or a pending one), with that version's private pictures under the same signed, ending address, is never cached or indexed, and is recorded in the item's history. |
| Order set by hand | An integer `position` per item and list, kept by the core and changed through `order-set`; listings may sort by it. Dragging and keyboard moves are the host's list control. |
| Terms explained inside text | Hook `<id>.annotate`: receives the plain text of a formatted field once per revision and returns ranges with a title, a short explanation and a link on this site. The input names the item, its type and the field, and leaves out headings, links and code. The reply may ask for a link, a tooltip or both, and for the first use only. Results are kept until the text or the package's records change. The host marks them up; the text itself cannot change. |
| Pictures from other sites in admin screens | An `image` in an admin document may name a picture at a granted host; the host fetches, checks and serves it, and nothing is kept unless it is imported. |
| Columns and actions in the content list | `[[list_columns]]` and `[[list_actions]]`: text columns and bulk or single actions in the core's lists, with the account's own rights on every item. |
| Formatted text and translations from a package | `entity-save` accepts formatted fields in a format the administrator chose for the package, held to that format's sanitiser, and `translation-save` writes a translation of an item as a draft or, with a separate grant, published. The revision names the package. |
| Reading a picture | `media-read`: the bytes of an image derivative up to 1 MB, for packages with `media:read`, never of a private file it was not given. |
| Packages that change another's result | `[[filters]]` in the callee (cart lines, price, shipping rates, product options): declared input and output, called in a set order through the same broker as `package-call`; the callee checks every reply and drops one that breaks its rules (a negative price, a total that does not add up). |
| Acting as the signed-in person | `as_visitor` on the entity, translation and media functions, inside a request from a signed-in person: the core checks that person's rights, formats, stages and field access, and the revision names both them and the package. The grant is the narrower of the person's and the package's. It cannot be stored or used from a job. Formatted text and compositions are accepted this way. |
| Showing content | `content:visible`: `content-get` and `content-query` of published content and terms, always as the visitor. `entity:read:<type>` stays for packages that work with drafts. |
| Content with a date or a stage | `entity-save` may set the creation date (`content:dates`), schedule publishing and ask for a stage move; the core's own rules decide each. |
| Filtering content | Entity queries also take author, terms, date ranges, stage, language and declared fields. |
| Large files in and out | Admin uploads through the media library's streamed upload, any type a package declares (XML, CSV, ZIP) read by it in parts of up to 1 MB from the holding area; `file-serve`: the host streams a private file for an allowed request and sends `file.served` when it is done. |
| Headings of a page | `page.outline` in a piece's input: the item's headings with levels and the anchors the core gives them. |
| Tables and grids | `table` with `editable` cells of declared types, saved in one action and checked cell by cell; frozen header; column choice; also as cards on small screens. `gallery` layouts: grid, justified, masonry, slides, single; captions, order, paging. |
| May this visitor see it | `can-view(items)`: the core's own answer for the visitor of this request, for up to 100 items. A package that shows something about an item (a comment, a review, a related post) must ask first; the host also drops links to items the visitor may not view. |
| What refused visitors get | `site:gate` rules take a message, a teaser (the summary field) or a page on this site, per rule. Composition parts and menu items take the piece conditions above, plus roles, decided on the server. |
| Identity in a piece | A piece with `cache = "none"` and `visitor:read` receives the account id and roles; others never do. |
| Sign-in and sign-up pages | `[[sign_in_methods]]` adds a provider's button through the core; `[[sign_up_fields]]` adds declared fields. Providers other than OpenID Connect are adapters in the core, not in a package. |
| Linking an outside identity | An identity is joined to an existing account only while that person is signed in to it. A matching address alone never joins them, verified or not: the visitor is asked to sign in first. |
| Joining and paying in one step | A public form may create an account (`accounts:sign_up`): the core creates it, sends the confirmation and keeps the package's pending order until it is done. |
| A person managing their account | `[[account_pages]]` may show and change the account's own profile card and picture with `as_visitor`; name, address and password stay on the core's pages. |
| Progress in a video or lesson | The `video` and `audio` nodes send `media.progress` in quarters, for a signed-in visitor's own request only. |
| Profiles in a directory | `entity:read:card` stays refused. `cards-visible(filter)` (`cards:visible`) returns only cards, and only fields, that the visitor of this request may see by each person's own audience choices, decided by the core. No unlisted total, no search on hidden fields, not available to jobs or hooks. |
| Sliders | `slides` also takes: layers of typed nodes with positions per device class, transitions from a fixed set, autoplay with a visible pause, dots, arrows and thumbnails, swipe, linked slides and full width. No package CSS: appearance settings only. |
| Menus | `menu_panel` also takes columns, icons, badges and pictures per item, a flyout or full width, and the core's small-screen menu with the same panels as accordions. Hover may open a panel only in addition to click and keyboard. |
| Missing pages, answered at once | `[[redirect_rules]]`: patterns a package or administrator declares (exact, starts with, a limited regular expression with a time cap), matched by the core before it answers 404, so the first visit is covered. |
| Reading a finished page | `page-snapshot(item)`: the server-rendered public page as an outline (landmarks, headings, links, images with their text, form labels, colour pairs), as an anonymous visitor sees it, for jobs with `page:inspect`. Not the raw HTML. |
| Links to other sites in public pieces | `link` and `button` take an `https` address an administrator or editor typed, never one from a visitor's input unless the piece marks it as such (then `nofollow ugc`). Sponsored links are marked `sponsored`. |
| Choosing a person in the admin | Input `account`: the core's picker, for administrators with the right to list accounts; the package gets the id and display name of the one chosen. |
| New replies without reloading | A node may ask to be refreshed at an interval of 10 seconds or more while the page is in view. Long answers may be sent in parts through the same node. |
| Sender | Mail may use a sender name and an address from a list the administrator confirmed. |

Refused on purpose, and marked so in the checklists: package CSS and scripts, blocking or scanning other scripts (the
site loads none), an accessibility overlay widget, and a log of typed passwords.

### As built: the interface layer

The interface, manifest checks, broker gates, host traits, in-memory host and SDK exist for what is listed
here; every service answers `unavailable` until its kernel file is filled in. Filled in: `plugin_packages.rs`
(calls, filters, slots), of `plugin_visitors.rs` uploads, the form challenge, signals, guests, returning browsers
and file grants, and batches and searches in `plugin_records.rs`.

| Group | WIT interface | Host trait | Kernel file |
|---|---|---|---|
| Between packages | `packages` | `PackagesService` | `plugin_packages.rs` |
| Content | `content` | `ContentService` | `plugin_content.rs` |
| Public pages | `visitors` | `VisitorsService` | `plugin_visitors.rs` |
| Administration | none: `handle-action` with `from: host` | `PluginManager::draw_panel`, `draw_card`, `list_column`, `list_action` | `plugin_admin.rs` |
| Mail and other services | `outside` | `OutsideService` | `plugin_outside.rs` |

Where it differs from the tables above, and why:

- **Whose request** is decided by the host (`RequestScope`), never by the guest. What concerns the visitor is
  refused in hooks, jobs and schedules; what sets a cookie or writes in a person's name also on a `GET`; what
  changes the site for everyone works only from an administration route that is not a `GET`, or a job. A
  package called by another keeps the visitor and loses the administration.
- **Filters** are called one by one by the package that owns them, which accepts or drops each answer.
- **A restriction hook may not call another package**: its decision is cached, and nothing would forget it.
- **Address lists** are matched against a setting an administrator typed (`client-listed`), not ranges the
  package passes: with those it could find the address by halving.
- **`as_visitor` and formats**: a package's own text takes the format the administrator chose; a format hidden
  in a plain field value is refused. Compositions are written by persons only.
- **A connection's token** is added by the broker after the package's headers are checked, and an answer that
  repeats it is withheld.
- **Mail to a role** reports neither recipients nor their number, in the answer or in `mail.result`.
- **Events about a package's own** piece, link, file or message name it and reach no other package.
- **Updating a page in part** is two nodes, `region` and `updates`, not fields of `button` and `form`.
- **Larger nodes** are new nodes beside the old ones: `pictures` beside `gallery`, `schedule` beside `calendar`,
  `grid` beside `table`.

Not in the interface yet: position, size and overlay options of `popup` and `bar`; icons and appearance values on
nodes; `menu_panel` and `<id>.annotate`; `[[fonts]]`, `[[icons]]`, `[[sign_in_style]]`, `[[sign_in_methods]]`,
`[[sign_up_fields]]` and accounts made by a form (`accounts:sign_up`); `media.progress`; `actor` on entity
events; more in `page.viewed`; `page.outline`; streamed uploads of administrators and long answers in parts;
alternate languages in `page.head`; shopping and other feeds beyond podcasts.

### Reconciling the checklists

The checklists were written while this contract grew, so their "Host gaps" overstate what is missing. When the interface is
built, each package's builder rechecks its gaps against the interface as it is, before writing code, and updates the rows.
