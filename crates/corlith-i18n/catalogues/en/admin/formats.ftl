### Text formats: what each keeps, and who may use it.

admin-formats-title = Text formats
admin-formats-description = A text format decides what an author's text becomes: which markup is kept, which is removed. Everything else is removed by the sanitiser, whatever the format.
admin-formats-empty = No text formats.
admin-formats-format = Format
admin-formats-machine-name = Machine name
admin-formats-keeps = Keeps
admin-formats-elements = { $count ->
    [one] { NUMBER($count, useGrouping: "false") } element
   *[other] { NUMBER($count, useGrouping: "false") } elements
}
admin-formats-more-than-basic = More than basic HTML
admin-formats-filters = Filters
admin-formats-who = Who may use it
admin-formats-admins-only = Administrators only
admin-formats-version = Version

## The form of one format.
admin-formats-filter-escape-text = Escape all markup (plain text)
admin-formats-filter-line-breaks = Paragraphs and line breaks from blank lines and new lines
admin-formats-filter-markdown = Markdown
admin-formats-filter-auto-link = Links for bare web and email addresses
admin-formats-filter-heading-ids = Anchors on headings
admin-formats-limit-input = Largest text (bytes)
admin-formats-limit-output = Largest rendered output (bytes)
admin-formats-limit-depth = Deepest nesting of elements
admin-formats-limit-elements = Most elements
admin-formats-form-description = Text format { $name }, version { $version }. Changes are recorded in the audit log.
admin-formats-all = All text formats
admin-formats-restricted-title = This format keeps more than basic HTML
admin-formats-restricted-text = Only administrators can let people use it, and never visitors who are not signed in.
admin-formats-stricter-title = You can make this format stricter
admin-formats-stricter-text = Letting it keep more (elements, attributes, link kinds, image hosts, larger limits) needs an administrator.
admin-formats-form-label = Text format
admin-formats-name-shown = Name shown to authors
admin-formats-trusted-only = Meant for trusted roles only
admin-formats-trusted-only-help = A marker for administrators; who may use the format is decided below.
admin-formats-filters-help = Applied in this order, before the sanitiser (which always runs last).
admin-formats-raw-html = HTML written inside Markdown
admin-formats-raw-html-escape = Shown as text
admin-formats-raw-html-sanitise = Kept where this format allows it
admin-formats-elements-kept = Elements kept
admin-formats-elements-kept-help = Anything else is removed; its text is kept.
admin-formats-attribute-on = { $attribute } on { $element }
admin-formats-global-attributes = Attributes kept on every element
admin-formats-links = Links and images
admin-formats-scheme = { $scheme }: addresses
admin-formats-relative = Addresses on this site (relative addresses)
admin-formats-nofollow = Tell search engines not to follow links
admin-formats-blank = Links may open a new window
admin-formats-keep-heading-ids = Keep anchors on headings
admin-formats-no-image-hosts = Images come only from this site (no other image hosts are allowed by the site's settings).
admin-formats-image-host = Images from https://{ $host }
admin-formats-max-dimension = Largest image width or height (pixels)
admin-formats-max-dimension-help = Larger sizes are removed. Images are always loaded lazily and without a referrer.
admin-formats-limits = Limits
admin-formats-save = Save format
admin-formats-who-form = Who may use this format
admin-formats-who-help = Administrator roles may always use it.
admin-formats-admin-badge = Administrator roles hold every permission
admin-formats-confirm = I understand that every signed-in user will be able to use this format
admin-formats-save-who = Save who may use it
