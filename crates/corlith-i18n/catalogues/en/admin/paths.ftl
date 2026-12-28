### Addresses: aliases, patterns, settings and redirects.

admin-paths-nav = Addresses
admin-paths-nav-aliases = Aliases
admin-paths-nav-patterns = Patterns
admin-paths-nav-redirects = Redirects

## Aliases.
admin-paths-state-queued = Waiting to start
admin-paths-state-running = Running
admin-paths-state-done = Finished
admin-paths-state-failed = Failed
admin-paths-all-types = every content type and term set
admin-paths-regeneration = Regeneration of { $scope }
admin-paths-progress = { $state }: { NUMBER($done, useGrouping: "false") } of { NUMBER($total, useGrouping: "false") } items checked, { NUMBER($changed, useGrouping: "false") } changed.
admin-paths-progress-label = Regeneration progress
admin-paths-regenerate = Regenerate aliases
admin-paths-regenerate-of = Regenerate aliases of
admin-paths-regenerate-help = Rewrites the generated aliases from the patterns. Aliases set by hand are kept; old addresses redirect.
admin-paths-all-types-option = All content types and term sets
admin-paths-edit-address = Edit the address { $path }
admin-paths-address = Address
admin-paths-title = Addresses
admin-paths-description = The addresses (aliases) content is reached at, how they are generated and what happens to old ones.
admin-paths-search = Search the addresses
admin-paths-search-label = Search addresses and titles
admin-paths-reset = Reset
admin-paths-empty = No content has an address yet.
admin-paths-empty-search = No address matches this search.
admin-paths-content = Content
admin-paths-unseen-item = (deleted, or not shown to you)
admin-paths-collisions = Addresses naming more than one item
admin-paths-collisions-help = These were stored before the site refused them, and only one of each can answer. Give the others a new address.
admin-paths-collision-redirect = A redirect made by hand
admin-paths-set = Set
admin-paths-manual = Manual
admin-paths-generated = Generated
admin-paths-changed = Changed
admin-paths-delete = Delete the address { $path }
admin-paths-delete-title = Delete the address { $path }?
admin-paths-delete-message = The address then redirects to the content, so links to it keep working.

## Patterns.
admin-paths-patterns-for = Patterns for { $label }
admin-paths-pattern-alias = Address pattern
admin-paths-pattern-title = Page title pattern
admin-paths-pattern-description = Description pattern
admin-paths-tokens-help = Tokens: { $tokens }
admin-paths-patterns-title = Address patterns
admin-paths-patterns-description = A pattern is text with tokens in braces. Leave a pattern empty for none. Generated addresses follow the pattern when content or a term is saved; a term's children follow when it moves.
admin-paths-tokens = Tokens
admin-paths-no-tokens = No tokens are available.
admin-paths-no-types = There are no content types.
admin-paths-no-term-sets = There are no term sets.
admin-paths-content-types = Content types
admin-paths-term-sets = Term sets
admin-paths-term-set-option = Term set: { $label }

## Settings.
admin-paths-case-redirect = Redirect to the stored spelling
admin-paths-case-not-found = Answer not found
admin-paths-settings-title = Address settings
admin-paths-settings-description = How addresses are written, and what search engines are told.
admin-paths-transliterate = Turn accented and non-Latin letters into plain ones in generated addresses
admin-paths-case = An address in the wrong letter case
admin-paths-case-help = What a visitor gets who types an address with different upper and lower case letters than the stored one.
admin-paths-sitemap = Publish a sitemap
admin-paths-sitemap-help = Lists the front page and every item a visitor who is not signed in may view, except those hidden from search engines.
admin-paths-robots = robots.txt
admin-paths-robots-restore = Restore the default robots.txt
admin-paths-redirects-per-item = Old addresses kept per page
admin-paths-redirects-per-item-help = When a page's address changes, its old one redirects to it. Each page keeps this many of its newest old addresses (1–1000); older ones stop redirecting.
admin-paths-view = View
admin-paths-the-sitemap = the sitemap
admin-paths-and = and
admin-paths-as-seen = as visitors and search engines see them.

## Redirects.
admin-redirects-old = Old address
admin-redirects-old-help = A path on this site, like /old-page.
admin-redirects-goes-to = Goes to
admin-redirects-goes-to-external = A path on this site, or an http(s) address elsewhere.
admin-redirects-goes-to-local = A path on this site. An address elsewhere needs the restricted permission to create redirects to other sites.
admin-redirects-prune = Delete unused automatic redirects
admin-redirects-unused = Unused for at least (days)
admin-redirects-unused-help = Only redirects made automatically, and not used for that long, are deleted.
admin-redirects-prune-button = Delete unused…
admin-redirects-prune-title = Delete unused automatic redirects?
admin-redirects-prune-message = Every automatic redirect that has not been used for { NUMBER($days, useGrouping: "false") } days is deleted for good.
admin-redirects-title = Redirects
admin-redirects-description = Send visitors from an old address to a new one. Changing an address also makes a redirect on its own.
admin-redirects-add = Add a redirect
admin-redirects-add-button = Add redirect
admin-redirects-search = Search the redirects
admin-redirects-search-label = Search addresses
admin-redirects-reset = Reset
admin-redirects-empty = No redirects yet.
admin-redirects-empty-search = No redirect matches this search.
admin-redirects-edit = Edit the redirect from { $source }
admin-redirects-kind = Kind
admin-redirects-made = Made
admin-redirects-automatic = Automatic
admin-redirects-by-hand = By hand
admin-redirects-hits = Hits
admin-redirects-last-used = Last used
admin-redirects-never = Never
admin-redirects-delete = Delete the redirect from { $source }
admin-redirects-delete-title = Delete the redirect from { $source }?
admin-redirects-delete-message = Visitors who use the old address will get a not found page.
admin-redirects-clean-up = Clean up

## The pages of plugins.
admin-paths-nav-plugins = Plugins’ pages
admin-paths-plugins-title = Addresses of plugins’ pages
admin-paths-plugins-description = Where the public pages of plugins answer on the site. Links and search engines follow a change at once.
admin-paths-plugins-empty = No running plugin has public pages.
admin-paths-plugins-page = Address of { $address }
admin-paths-plugins-proposed = The plugin proposes { $address }. Keep the parts in braces. Empty: only at its own address.
admin-paths-plugins-taken = Not in use: another page has this address
admin-paths-plugins-saved = The addresses were saved.
