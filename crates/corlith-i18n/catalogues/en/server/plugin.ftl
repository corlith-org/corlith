### What an administrator is told about a package: manifest problems, the consent screen's sentences, grants and settings.

plugin-manifest-too-large = plugin.toml exceeds { NUMBER($max, useGrouping: "false") } bytes
plugin-manifest-not-utf8 = plugin.toml is not UTF-8
plugin-id-too-long = must be at most { $max } characters
plugin-id-too-long-for-namespace = plugin ids are at most { $max } characters
plugin-theme-only = only a package of `kind = "theme"` declares `[theme]`
plugin-theme-needs-spec = a theme package declares `[theme]`
plugin-theme-no-code = a theme package runs no code: it cannot declare capabilities, hooks, routes, permissions, settings, dependencies or security_critical
plugin-catalogues-count = at most { $max } catalogues may be declared
plugin-catalogue-language = must be a lower-case language code
plugin-catalogue-path = must be the path of a `.ftl` file among the package's assets
plugin-dependency-self = a package cannot depend on itself
plugin-dependencies-count = at most { $max } dependencies
plugin-capability-twice = `{ $capability }` is listed twice
plugin-capabilities-count = at most { $max } capabilities
plugin-hook-name-invalid = `{ $hook }` is not a valid hook name
plugin-hook-twice = `{ $hook }` is listed twice
plugin-hook-priority = priority of `{ $hook }` must be within { $min }..={ $max }
plugin-hooks-count = at most { $max } hooks
plugin-permission-id = `{ $id }` must be a valid permission id starting with `{ $prefix }`
plugin-permission-twice = `{ $id }` is declared twice
plugin-permissions-count = at most { $max } permissions
plugin-route-path = path `{ $path }`: { $why }
plugin-route-twice = `{ $method } { $path }` is declared twice
plugin-route-needs-permission = `{ $method } { $path }` must name a permission
plugin-route-permission-invalid = `{ $id }` is not a valid permission id
plugin-route-permission-foreign = `{ $id }` is a plugin permission this plugin does not declare
plugin-route-permission-missing = route permission `{ $id }` does not exist
plugin-route-title = path `{ $path }`: only a GET page of the administration without placeholders can have a title
plugin-routes-count = at most { $max } routes
plugin-config-default-type = default of `{ $key }` does not match its type
plugin-config-entries-count = at most { $max } config entries
plugin-config-unknown = `{ $key }` is not a setting of plugin `{ $plugin }`
plugin-config-type = `{ $key }` must be of type { $kind }
plugin-config-required = required setting `{ $key }` has no valid value
plugin-text-empty = must not be empty
plugin-text-too-long = must be at most { NUMBER($max, useGrouping: "false") } bytes
plugin-text-control = must not contain control or bidirectional-override characters
plugin-fetch-method = unsupported HTTP method
plugin-key-hex-expected = expected 64 hex characters
plugin-key-hex-digits = a publisher key is 64 hex digits
plugin-ledger-key-short = the publisher ledger key must be at least { $min } bytes
plugin-ledger-key-not-hex = the publisher ledger key is not hex
plugin-grant-unrequested = not requested by the plugin: { $capabilities }
plugin-grant-missing = the plugin requires these capabilities and cannot start without them: { $capabilities }
plugin-interface-mismatch = plugin.toml declares api_version { $api_version } ({ $declared }), but the component was built against { $built }
plugin-capability-invalid = `{ $value }` is not a valid capability: { $why }
plugin-capability-log = Write messages to the site log.
plugin-capability-kv = Store and read its own private key/value data.
plugin-capability-entity-read = Read every `{ $entity_type }` entity, including unpublished ones.
plugin-capability-entity-write = Create, change and delete `{ $entity_type }` entities.
plugin-capability-config-read = Read its own configuration settings.
plugin-capability-http-fetch = Send data to and receive data from https://{ $host }.
plugin-capability-visitor-read = See who each visitor is: their account id and roles in the access checks and listings it subscribes to, what they search for and filter by in those listings, and their menu on every page.
plugin-capability-records = Keep records of its own (orders, bookings, answers…) in collections it declares.
plugin-capability-mail-send = Send e-mail to anyone, from the site's own address or another sender in its mail settings.
plugin-capability-jobs = Do work in the background and at set times.
plugin-capability-visits-read = See which pages are viewed, from which sites and kinds of device, without who viewed them.
plugin-capability-page-head = Set the title, description and other metadata of every page, which search engines and social networks read.
plugin-capability-page-pieces = Offer pieces that editors can place on pages.
plugin-capability-media-read = Read every file of the media library, including private ones.
plugin-capability-media-public = See the public files of the media library, never a private one.
plugin-capability-media-write = Add files to the media library and change their names and descriptions.
plugin-capability-content-meta = Change the addresses, search titles and descriptions of content, hide it from search engines, and add redirects.
plugin-capability-redirect = Send visitors to https://{ $host } after they submit a form.
plugin-capability-accounts-sign-in = Sign visitors in, and create accounts for them, through an outside service whose answer Corlith checks itself. Never for an account with an administrative role.
plugin-capability-accounts-roles = Give accounts the roles an administrator lists in its settings, until a set date, and take them back. Never an administrative role.
plugin-capability-package-call = Ask the package “{ $package }” to do what that package offers others. It gets that package's answers, never its rights.
plugin-capability-content-dates = Set the creation date of content it writes, and when content is published or taken back by itself.
plugin-capability-content-visible = Read published content and terms, only as the visitor asking may see them, and as anyone may when nobody asks. Never drafts or anything hidden from that visitor.
plugin-capability-translations-publish = Publish translations it writes, without anyone reading them first.
plugin-capability-content-preview = Make links that show the latest version of an item, unpublished ones too, to whoever has the link, for up to 90 days.
plugin-capability-page-inspect = Read finished public pages as an anonymous visitor sees them, in the background.
plugin-capability-uploads = Receive files visitors send with its forms, and keep them for itself.
plugin-capability-client-signals = Learn of whoever sends a form a mark that changes every day, their country and how often they sent one, but not their address.
plugin-capability-client-address = See the network (IP) address of visitors who send it something, which is personal data.
plugin-capability-visitor-contact = See the name and e-mail address of a signed-in person while they use one of its pages.
plugin-capability-visitor-guest = Recognise a browser without an account for 30 days after it sent something, such as a filled basket.
plugin-capability-visitor-returning = Remember in a visitor’s browser that they took part in something, such as a poll.
plugin-capability-files-grant = Give one person a link to a private file, for a time and a number of downloads.
plugin-capability-consent = Record what visitors agree to, which decides whether content of other sites is loaded and visits are counted.
plugin-capability-site-gate = Close the site or parts of it to visitors, leave parts open, and decide who passes, who never does and for how long. It may tell visitors that a closed page does not exist. Signing in and the administration always stay open.
plugin-capability-redirects-rules = Decide where addresses that do not exist lead, always to pages of this site.
plugin-capability-links-short = Make addresses of this site that lead to other sites, when an administrator asks for it.
plugin-capability-site-files = Write the site’s text files for machines: llms.txt, ads.txt, security.txt, an IndexNow key and additions to robots.txt.
plugin-capability-sitemap-pages = List its own public pages in the sitemap that search engines read.
plugin-capability-cards-visible = List people of the site to a visitor, with only what each of them shows that visitor.
plugin-capability-accounts-observe = Learn when an account is created or signed in to, by its id only.
plugin-capability-accounts-ask = For the mails and notices it sends: ask in the background whether an account it already knows may see an item it may read itself, and see that account’s name for people who may see accounts. If it is also told of new accounts and sign-ins, it can find out in this way who may see what.
plugin-capability-http-fetch-configured = Send and receive data through hosts an administrator types into its settings.
plugin-capability-connections = Use accounts of the site at other services, after an administrator signs in there, without seeing the access keys.
plugin-capability-links-results = See which links in published content work and where they are used.
plugin-hook-needs-capability = hook `{ $hook }` delivers data that needs the `{ $capability }` capability
plugin-hook-unavailable = hook `{ $hook }` is not available to plugins (no module classifies what it carries)
plugin-hook-description = { $data ->
        [entity] Receives `{ $entity_type }` entities (or their subtype and field definitions) as they are processed, including unpublished ones; for access checks, listings and deletions it also learns whether the visitor is signed in and which `{ $entity_type }` permissions they hold (who they are and their roles only with `visitor:read`); of a listing it sees only the subtypes it is limited to (the visitor's search terms and filters only with `visitor:read`)
        [page] Receives the shared properties of every page (site name, properties added by others; the visitor's menu only with `visitor:read`), never the visitor's account, messages, form errors or form input
        [own] Receives calls addressed to this plugin only
        [visits] Receives batches of page views (path, referring site, campaign, kind of device, language, country), without who viewed them; the mark that tells visitors apart changes every day
        [head] Receives the address, title and description of each page as it is shown
        [events] Receives batches of what happens on public pages (missing pages, searches), without who did it; words that look like an address or a number of a person are left out
        [own_events] Receives batches of how often its own pieces, links, files and messages are used, without by whom
        [accounts] Receives the id of an account when it is created or signed in to
       *[open] Receives a notification that carries no site data
    }{ $effect ->
        [notify] ; it cannot change anything through this hook.
        [entity_veto] ; with `entity:write:{ $entity_type }` it can stop the operation.
        [entity_collect] ; with `entity:write:{ $entity_type }` it can add validation errors or restrictions (and so block the operation).
        [entity_alter] ; with `entity:write:{ $entity_type }` it can change their contents.
        [describe] ; it can add metadata Corlith checks and writes, never markup.
        [extend] ; it can add new properties, never change existing ones.
        [veto] ; it can stop the operation.
        [collect] ; it can add to the result.
       *[alter] ; it can change the payload.
    }
plugin-needs-interface = `{ $what }` needs api_version = "{ $version }"
plugin-declaration-needs-capability = needs the `{ $capability }` capability
plugin-declared-twice = `{ $name }` is declared twice
plugin-declared-count = at most { $max } entries
plugin-collection-invalid = collection `{ $collection }`: { $why }
plugin-personal-unsaid = collection `{ $collection }`: the package takes data from a public form, an account or a visitor. Name the field with the person's address (`personal`) or id (`personal_id`), leave finding them to the package’s hooks (`personal_by_hook`), or say in a sentence why the records are about nobody (`not_personal`)
plugin-personal-hooks = handle both `{ $id }.personal_export` and `{ $id }.personal_erase`, or neither
plugin-personal-by-hook-needs-hooks = collection `{ $collection }`: `personal_by_hook` needs both hooks, `{ $id }.personal_export` and `{ $id }.personal_erase`
plugin-schedule-invalid = schedule `{ $name }` needs a name of lowercase letters, digits and `_`, and either `every` (from "5m" to "31d") or a `cron` of five fields
plugin-pieces-need-hook = pieces are drawn by the hook `{ $hook }`, which is not subscribed to
plugin-piece-name = `{ $name }` is not a piece name (lowercase letters, digits and `_`)
plugin-piece-secret = piece `{ $name }` cannot have a secret setting: what an editor fills in is content
plugin-route-mount-public = `{ $method } { $path }`: only a public GET route can have a site path
plugin-route-mount-invalid = `{ $method } { $path }`: the site path must start with a fixed segment that is not the site's own, and have the placeholders of the route
plugin-route-mount-twice = `{ $method } { $path }`: another route has this site path
plugin-route-webhook-public = `{ $method } { $path }`: a webhook is a public POST route without a permission
plugin-route-challenge-public = `{ $method } { $path }`: only a public POST route that is no webhook can have a challenge
plugin-route-signed-in-public = `{ $method } { $path }`: `signed_in` is for public routes; an administration route has its permission
plugin-route-signature-headers = `{ $method } { $path }`: only a webhook names signature headers, each once and in lower case, and none that carries credentials or an address
plugin-roles-need-setting = giving roles needs a setting `{ $key }` of type `list` without a default, for an administrator to fill in
plugin-config-options = `{ $key }`: a choice lists its options, each once; no other type has any
plugin-config-secret-default = `{ $key }` is secret, so it cannot have a default: everyone who has the package could read it
plugin-declares-records = Keeps records called “{ $collection }” until it is uninstalled.
plugin-declares-records-for = Keeps records called “{ $collection }”, each until { $days } days after its last change.
plugin-declares-personal = The records “{ $collection }” are about people, found by the e-mail address in “{ $field }”: they are part of the site's export and erasure of personal data.
plugin-declares-personal-id = The records “{ $collection }” are about people, found by the account or guest in “{ $field }”: they are part of the site's export and erasure of personal data.
plugin-declares-personal-by-hook = The records “{ $collection }” can name people, whom the package finds itself: it tells the site and erases them on request.
plugin-declares-not-personal = The records “{ $collection }” are about nobody, says the package: “{ $why }”
plugin-declares-personal-unsaid = The package takes data from people but does not say whether the records “{ $collection }” are about them: the site's export and erasure of personal data leave these out.
plugin-declares-personal-hooks = Tells the site, and erases on request, what else it keeps about a person.
plugin-declares-personal-kv-unsaid = The package takes data from people and keeps values of its own, but cannot tell or erase what those say about a person.
plugin-declares-schedule = Runs the job “{ $name }” by itself ({ $when }).
plugin-declares-public = Answers everyone, signed in or not, at { $method } { $path }.
plugin-declares-public-permission = Answers visitors with the permission `{ $permission }` at { $method } { $path }.
plugin-declares-webhook = Lets other services call it at { $path }; it must check for itself who is calling.
plugin-declares-piece = Offers the piece “{ $title }”.
plugin-declares-piece-uncached = Offers the piece “{ $title }”; pages showing it are built anew for every visitor.
plugin-declares-secret = Asks for a secret: “{ $title }”.
plugin-section-invalid = { $section } `{ $name }`: { $why }
plugin-declares-action = Does “{ $name }” when asked by: { $packages }.
plugin-declares-action-any = Does “{ $name }” for any other package that may call it.
plugin-declares-filter = Shows other packages its value “{ $name }”, and lets them propose another.
plugin-declares-filter-handler = Sees the value “{ $name }” of the package “{ $package }” and may propose another.
plugin-declares-slot = Shows the piece “{ $name }” of the package “{ $package }” among its own content.
plugin-declares-content-type = Adds the content type “{ $label }” ({ $name }) with these fields: { $fields }. It and its content stay when the package goes.
plugin-declares-content-type-at = Adds the content type “{ $label }” ({ $name }), shown at { $address }, with these fields: { $fields }. It and its content stay when the package goes.
plugin-declares-account-page = Adds the page “{ $title }” to every signed-in person’s own account pages.
plugin-declares-measure = Has the site count what visitors do on its pages, without who they are: { $name } ({ $what }) { $pattern }
plugin-declares-redirect = Answers missing pages at { $pattern } with { $target } ({ $status }).
plugin-declares-guest-scope = Recognises visitors without an account by the same id as the plugin “{ $package }”.
plugin-declares-admin = { $section ->
        [panels] Shows “{ $title }” beside the form of `{ $entity_type }`, where it sees what is being written before it is saved.
        [cards] Shows “{ $title }” on the dashboard.
        [list_columns] Adds the column “{ $title }” to the list of `{ $entity_type }`.
       *[list_actions] Adds “{ $title }” to what can be done with items in the list of `{ $entity_type }`.
    }
plugin-declares-connection = Works with an account of the site at “{ $title }”: an administrator signs in at { $authorize }, and the access is used only with { $hosts } (rights: { $scopes }).
plugin-declares-host = Sends data to the host an administrator types into “{ $title }”.
