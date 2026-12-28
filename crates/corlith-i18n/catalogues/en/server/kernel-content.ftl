### Text the kernel's content modules show to people: documents, listings, files, search, terms, text formats, languages, publishing, addresses, review stages and themes.

## Shared

kernel-problem-at = { $key }: { $problem }

## Presentations and entry forms

kernel-display-not-presentation = is not a presentation: { $error }
kernel-display-not-entry-form = is not an entry form: { $error }
kernel-named-so = describes `{ $name }`; the document must be named so
kernel-display-form-refused = this form cannot be offered right now (an extension refused it)
kernel-display-form-changed = this form cannot be offered right now (an extension changed it in a way that is not allowed)
kernel-display-too-many = a content type has at most { $max } of these
kernel-display-no-content-type = describes a content type that does not exist

## Compositions

kernel-composition-author = a composition can only be written by a signed-in author or the site itself
kernel-composition-piece = The piece “{ $name }” of the plugin “{ $plugin }” does not exist, or one of its settings is not filled in correctly.
kernel-text-no-format = the text format `{ $format }` does not exist
kernel-text-format-not-allowed = you may not use the text format “{ $label }”

## Listings

kernel-listings-permission = Define listings
kernel-listings-permission-description = Create, change and delete listings — saved queries over content with their own public pages, feeds, pieces and web API reads — also through configuration import and export (`listing.*`). A listing shows every visitor only what they may view, but its page takes a site path and its criteria decide what is published together, so this is restricted.
kernel-listings-not-a-listing = is not a listing: { $error }
kernel-listings-cover = listings cover { $first } or { $second }
kernel-listings-write-it-as = write it as `{ $path }`
kernel-listings-reserved-prefix = starts with `{ $prefix }`, which the site's own pages use
kernel-listings-no-presentation = `{ $subtype }` has no presentation `{ $presentation }`
kernel-listings-name-used = is used by another listing
kernel-listings-changed = The listing was changed since it was read: read it again and make your change on the listing as it is now.
kernel-listings-too-many = a site has at most { $max } listings
kernel-listings-types-gone = its content types no longer exist
kernel-listings-fields-hidden = it selects or sorts on fields some visitors may not see (field access handlers are subscribed for its content types)

## Files

kernel-media-upload = Upload files
kernel-media-upload-description = Upload files and images, and delete one's own files nothing uses. Only for roles an administrator assigns: it cannot be granted to visitors or to every signed-in user.
kernel-media-administer = Administer files
kernel-media-administer-description = See every file, private ones included, and delete any file nothing uses. Only for roles an administrator assigns.
kernel-media-purge = Erase files
kernel-media-purge-description = Erase any file and its renditions from storage even while content, a revision or the site's settings name it, after confirming with your password. What named it is left without it; copies cached elsewhere expire on their own. Only for roles an administrator assigns.

## Search

kernel-search-permission = Administer search
kernel-search-permission-description = Choose which content types are searched and which of their fields' text is indexed, and rebuild the index, also through configuration import and export (`search.settings`). Every visitor finds only what they may view, but what is indexed decides which text a search reaches, so this is restricted.
kernel-search-not-settings = is not the search settings: { $error }

## Terms

kernel-terms-too-deep = would make the term set deeper than { $max } levels
kernel-terms-own-parent = a term cannot be its own parent
kernel-terms-own-ancestor = would make the term its own ancestor
kernel-terms-may-not-rearrange = you may not rearrange this term set
kernel-terms-no-hierarchy = this term set has no hierarchy
kernel-terms-too-many-arranged = at most { NUMBER($max, useGrouping: "false") } terms can be arranged at once
kernel-terms-unknown-term = names a term that is not in this term set
kernel-terms-listed-twice = a term is listed twice
kernel-terms-position-range = a position is out of range
kernel-terms-title-problem = “{ $title }” { $problem }
kernel-terms-may-not-move = you may not move “{ $title }”
kernel-terms-arrangement-failed = the arrangement cannot be saved: { $errors }
kernel-terms-choose-existing = choose an existing term
kernel-terms-no-new-here = new terms cannot be added to this field
kernel-terms-new-name-problem = the new term's name { $problem }
kernel-terms-new-needs-name = a new term needs a name
kernel-terms-too-many-new = at most { $max } new terms can be added at once
kernel-terms-may-not-add = you may not add terms to this term set

## Text formats

kernel-text-loosen-by-admins = Only administrators can let a text format keep more markup (new elements, attributes, URL schemes or image hosts, larger limits, or markup that is no longer escaped).
kernel-text-deleted-in-use = The text format “{ $format }” goes, and { $items ->
    [one] an item is still written in it: its text is
   *[other] { $items } items are still written in it: their text is
} then shown as plain text.
kernel-text-permission-administer = Administer text formats
kernel-text-permission-administer-description = Change what each text format keeps (its filters, elements, attributes, image hosts and limits) and who may use it, also through configuration import and export (`text.format.*`). Letting a format keep more needs an administrator.
kernel-text-permission-use = Use the text format “{ $label }”
kernel-text-permission-use-description = Write formatted text in this format.
kernel-text-permission-use-wide-description = Write formatted text in this format, which keeps more than basic HTML (for example images or tables).
kernel-text-image-hosts = images from { $hosts } are not allowed by this site (text.image_hosts)
kernel-text-not-a-format = is not a text format
kernel-text-may-not-use = you may not use the text format “{ $label }”
kernel-text-previews-throttled = Too many previews in a short time; wait a moment.
kernel-text-item-problem = item { $item }: { $problem }
kernel-text-author = formatted text can only be written by a signed-in author or the site itself
kernel-text-render-failed = could not be rendered by its text format
kernel-text-not-a-text-format = is not a text format: { $error }
kernel-text-document-name = names the format `{ $format }`; the document must be `{ $document }`
kernel-text-label-taken = is already the name of the text format `{ $format }`

## Languages

kernel-language-code-too-long = is longer than { $max } characters
kernel-language-code-characters = may only hold letters, digits and hyphens
kernel-language-code-no-subtag = does not start with a language subtag (such as `en` or `pt`)
kernel-language-code-special = names no language (`und`, `mul`, `mis` and `zxx` are not allowed)
kernel-language-code-malformed = is not a well-formed language tag (language, then script, region and variants)
kernel-language-not-a-site-language = is not one of the site's languages
kernel-language-is-original = is the language of the original
kernel-language-bad-source = is not the language of the original or of one of its translations
kernel-language-translation-taken = is taken: the item already has a translation in this language
kernel-language-at-least-one = at least one language is needed
kernel-language-too-many = at most { $max } languages may be configured
kernel-language-code-twice = is configured twice
kernel-language-code-lower-case = must be written in lower case
kernel-language-name-length = must be 1 to { $max } characters of plain text
kernel-language-prefix-form = must be 1 to { $max } lower-case letters, digits and hyphens
kernel-language-prefix-used = is used by another language
kernel-language-domain-form = must be a lower-case host name without a port
kernel-language-domain-used = is used by another language
kernel-language-one-unprefixed = at most one language may have no URL prefix
kernel-language-default-unknown = must be one of the configured languages
kernel-language-default-disabled = the site language cannot be disabled
kernel-language-fallback-unknown = is not a configured language
kernel-language-fallback-too-many = at most { $max } languages
kernel-language-fallback-list = must list other configured languages, each once
kernel-language-translate = Translate into { $language }
kernel-language-translate-description = With a content type's translate permission: add, change and delete translations into { $language } (`{ $code }`). Shared fields are never changed by a translation.
kernel-language-still-used = { $language } (`{ $code }`) still has content written in it: delete or move that content first, or disable the language instead
kernel-language-prefix-reserved = is the start of one of the site's own addresses
kernel-language-unknown-document = is not a configuration document this site knows
kernel-language-not-settings = is not valid language settings: { $error }
kernel-language-permission-administer = Configure languages
kernel-language-permission-administer-description = Add, change, enable and disable the site's languages, choose the site language and how visitors' languages are chosen.
kernel-language-permission-override = Override the interface's wording
kernel-language-permission-override-description = Replace the wording of any message of the interface, in any language, for everyone. Warnings and confirmations are messages too.
kernel-language-permission-choose = Choose the admin's language
kernel-language-permission-choose-description = Pick the language of the admin interface for one's own account.

## Publishing

kernel-editorial-throttled = Too many requests in a short time; wait a moment.
kernel-editorial-copy-elsewhere = Another window has saved this draft since. Nothing was written over it. Reload this page to go on with that draft; what you changed here since is not in it.
kernel-editorial-permission-schedule = Schedule publishing
kernel-editorial-permission-schedule-description = Set when items one may edit are published or unpublished. The change is made with the scheduling account's own rights when it is due: an account that has lost them by then gets nothing done.
kernel-editorial-permission-administer = Administer publishing
kernel-editorial-permission-administer-description = Set the site's time zone, and how long a link that shares a preview may last.
kernel-editorial-bad-time-zone = is not a time zone name (such as `Europe/Berlin`)
kernel-editorial-bad-local-time = is not a date and time (YYYY-MM-DDTHH:MM)
kernel-editorial-skipped-local-time = does not exist in the site's time zone (a clock change skips it)
kernel-editorial-not-settings = is not valid publishing settings: { $error }
kernel-editorial-title-form = must be at most { $max } characters, without control characters
kernel-editorial-copy-too-large = is larger than { NUMBER($max, useGrouping: "false") } bytes
kernel-editorial-not-a-name = is not a name
kernel-editorial-may-not-schedule = you may not schedule publishing
kernel-editorial-revision-required = is required: a schedule is set on the version you saw
kernel-editorial-item-changed = the item changed since you opened it; reload it and set the schedule again
kernel-editorial-must-be-future = must be in the future
kernel-editorial-within-ten-years = must be within ten years
kernel-editorial-no-stage-move = this content type's review stages name no move for this schedule
kernel-editorial-may-not-move = you may not make the move this schedule would make, from the stage the item is in
kernel-editorial-pending-unpublish = It is still scheduled to be unpublished at { $time } ({ $zone }): that schedule stands and will take it offline; cancel it in the schedule section to keep it published.
kernel-editorial-permission-share = Share previews
kernel-editorial-permission-share-description = Make links that show an unpublished item one may edit to anybody who has the link, for some days, and withdraw them. A link ends when its maker loses this permission.
kernel-share-may-not = you may not share previews
kernel-share-days = must be from 1 to { $max } days
kernel-share-public = everybody can see the newest version of this item: there is no preview to share
kernel-share-too-many = has { $max } links already; withdraw one first

## Addresses, redirects and menus

kernel-paths-permission-aliases = Administer URL aliases
kernel-paths-permission-aliases-description = Change and delete any page's alias, regenerate aliases, edit the alias and page title patterns of content types, the sitemap and robots.txt, also through configuration import and export (`paths.*`).
kernel-paths-permission-redirects = Administer redirects
kernel-paths-permission-redirects-description = Create, change and delete redirects from paths of this site to other paths of this site, and delete unused automatic redirects.
kernel-paths-permission-external = Redirect visitors to other sites
kernel-paths-permission-external-description = Make redirects whose target is another site: visitors following a link to this site end up elsewhere, which phishing relies on. Needs redirects administration too.
kernel-paths-permission-menus = Administer menus
kernel-paths-permission-menus-description = Create, change and delete menus and their links (also from the content form), also through configuration import and export (`menu.*`).
kernel-paths-not-settings = is not valid path settings: { $error }
kernel-paths-other-type = names another content type than its document
kernel-paths-not-routed = names an entity type without public pages (only those have patterns)
kernel-paths-not-patterns = is not valid patterns: { $error }
kernel-paths-other-menu = names another menu than its document
kernel-paths-not-a-menu-document = is not a menu: { $error }
kernel-paths-source-form = must be a path on this site starting with one / (no spaces, control characters, backslashes, question marks, hashes or . and .. parts); only the number of an entry of another site may follow it, as ?p=12
kernel-paths-source-front-page = cannot be the front page
kernel-paths-status = must be 301, 302, 307 or 308
kernel-paths-unused-days = must be 1 to 3650
kernel-paths-menu-name-form = must be lower-case letters, digits and underscores, starting with a letter
kernel-paths-menu-exists = is already a menu
kernel-paths-too-many-menus = a site has at most { $max } menus
kernel-paths-built-in-menus = The main and footer menus cannot be deleted.
kernel-paths-not-a-menu = is not a menu
kernel-paths-parent-not-in-menu = the parent link is not in that menu
kernel-paths-menu-depth = menus are at most { $max } levels deep
kernel-paths-menu-not-valid = is not valid
kernel-paths-link-not-shown = links to nothing you may view of that kind
kernel-paths-menus-need-permission = Changing menus needs the `menus.administer` permission.
kernel-paths-not-a-content-type = is not a content type or term set
kernel-paths-held-with-review = is public: on an item in review, it changes only with a move that publishes the item, in the same save

## Review stages

kernel-stages-needs-a-move = the published state of this item follows its review stage: publish or unpublish it with a move
kernel-stages-live-needs-review = the published version of this item changes only through review: save the change as a new version and move it
kernel-stages-no-set-for-pending = this item has a version waiting in review, but its content type is in no stage set: add the content type to a stage set again first
kernel-stages-too-long = is longer than { $max } characters
kernel-stages-control-characters = may not contain control characters
kernel-stages-count = needs 2 to { $max } stages
kernel-stages-name-used = is used by another stage
kernel-stages-needs-live = needs a live stage (where items are published)
kernel-stages-needs-not-live = needs a stage that is not live
kernel-stages-not-a-stage = is not one of the stages
kernel-stages-start-live = may not be a live stage
kernel-stages-too-many-moves = at most { $max } moves
kernel-stages-move-name-used = is used by another move
kernel-stages-names-no-stage = names no stage
kernel-stages-from-unknown = `{ $stage }` is not one of the stages
kernel-stages-from-twice = names `{ $stage }` twice
kernel-stages-stay-live-only = a move may stay in its stage only when that stage is live
kernel-stages-not-a-move = is not one of the moves
kernel-stages-into-live = must be a move into a live stage
kernel-stages-into-not-live = must be a move into a stage that is not live
kernel-stages-too-many-subtypes = at most { $max } content types
kernel-stages-subtype-twice = names `{ $subtype }` twice
kernel-stages-not-a-set = is not a stage set: { $error }
kernel-stages-permission = Define review stages
kernel-stages-permission-description = Create, change and delete stage sets — the review stages of content types, the moves between them and which content types use them — also through configuration import and export (`stage_set.*`). A stage set decides which moves publish and unpublish content, so this is restricted.
kernel-stages-move-permission = { $set }: { $step }
kernel-stages-move-permission-description = Move items of the content types using “{ $set }” to “{ $to }”, for the items one may edit.
kernel-stages-in-use-removed = is in use: move the items in it to another stage first
kernel-stages-in-use-live-changed = is in use, so whether it is live cannot change: move the items in it first
kernel-stages-title-problem = “{ $title }” { $problem }
kernel-stages-pending-items = `{ $subtype }` has items with a pending version: publish or discard them before the content type leaves the stage set
kernel-stages-not-a-content-type = `{ $subtype }` is not a content type
kernel-stages-subtype-taken = `{ $subtype }` already uses the stage set `{ $set }`
kernel-stages-set-name-used = is used by another stage set
kernel-stages-too-many-sets = a site has at most { $max } stage sets
kernel-stages-note-too-long = is too long
kernel-stages-note-required = is required for this move
kernel-stages-newer-hidden = this item has a newer version you may not see
kernel-stages-not-this-items-move = is not one of this item's moves
kernel-stages-cannot-from = “{ $step }” cannot be made from “{ $from }”
kernel-stages-live-on-latest = a move into a live stage is made on the latest version
kernel-stages-may-not-make-move = you may not make the move “{ $step }”
kernel-stages-someone-else-moves = you changed this version, so someone else must make the move “{ $step }”
kernel-stages-changed = entity { $id } was changed by someone else
kernel-stages-no-stages = this item's content type has no stages

## Themes and placements

kernel-themes-not-a-site-language = `{ $language }` is not one of the site's languages
kernel-themes-not-a-menu = `{ $menu }` is not a menu
kernel-themes-not-a-block = must name an item of the `block` type
kernel-themes-not-a-term-set = `{ $set }` is not a term set
kernel-themes-not-a-piece-plugin = `{ $plugin }` is not an installed plugin that declares the hook `{ $hook }`
kernel-themes-not-a-listing = `{ $listing }` is not a listing
kernel-themes-not-installed = `{ $theme }` is not an installed and enabled theme
kernel-themes-cannot-be-used = `{ $theme }` cannot be used: { $problems }
kernel-themes-logo = must be a public image of the media library
kernel-themes-permission-administer = Administer themes
kernel-themes-permission-administer-description = Choose the site's theme, preview themes in one's own session and change theme settings (colours, fonts, options, logo), also through configuration import and export (`theme.*`). Installing, reviewing and removing theme packages needs plugin administration.
kernel-themes-permission-place = Place pieces
kernel-themes-permission-place-description = Choose which pieces (menus, the site's branding, text, custom content pieces, term lists, plugin pieces) the public pages show in which zones, in what order and on which pages, also through configuration import and export (`theme.placements`). A piece shows content only to visitors who may see it. Placements reach the sign-in and other credential pages too, so this is restricted.
kernel-themes-no-declaration = a theme package declares `[theme]`
kernel-themes-not-placements = is not a placements document: { $error }
kernel-themes-not-site-theme = is not a site theme document: { $error }
kernel-themes-not-running = `{ $theme }` is not a theme running on this site
kernel-themes-not-settings = is not theme settings: { $error }
kernel-films-not-settings = The settings of films are malformed: { $error }
kernel-renditions-not-settings = The settings of the image renditions are malformed: { $error }
kernel-renditions-label = must be at most { NUMBER($max, useGrouping: "false") } characters, without control or invisible ones
kernel-renditions-too-many = a site has at most { NUMBER($max, useGrouping: "false") } image renditions
kernel-renditions-name-taken = there is already a rendition of this name
kernel-renditions-changed = The rendition was changed since it was read: read it again and make your change on it as it is now.
kernel-renditions-fixed = The server’s settings file decides the image renditions.
kernel-renditions-in-use = The rendition “{ $name }” is in use and is not removed. Choose another size first, here: { $places }
