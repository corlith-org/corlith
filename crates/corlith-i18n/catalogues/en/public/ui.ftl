### Shared components of public pages (also used by the admin).

## Navigation landmarks.
ui-breadcrumb = Breadcrumb
ui-languages = Languages
ui-pagination = Pagination

## Pages of results.
ui-pagination-showing = Showing { NUMBER($first, useGrouping: "false") }–{ NUMBER($last, useGrouping: "false") } of { NUMBER($total, useGrouping: "false") }
ui-pagination-page = Page { NUMBER($page, useGrouping: "false") } of { NUMBER($pages, useGrouping: "false") }
ui-pagination-page-only = Page { NUMBER($page, useGrouping: "false") }

## Messages that arrive with a page.
ui-flash-success = Success
ui-flash-info = Information
ui-flash-warning = Warning
ui-flash-error = Error
ui-flash-dismiss = Dismiss message

## Search.
ui-search-site = Search the site
ui-search-again = Search again
ui-search-field = Search for

## Listings.
ui-listing-empty = Nothing to show here yet.
ui-listing-first = First page
ui-listing-count = { $count ->
    [one] { NUMBER($count, useGrouping: "false") } result
   *[other] { NUMBER($count, useGrouping: "false") } results
  }
ui-listing-more = More
ui-listing-feed = Feed
ui-listing-group-none = Without
ui-listing-group-count = Number
ui-listing-group-sum = { $field }, total
ui-listing-group-average = { $field }, average
ui-listing-group-minimum = { $field }, from
ui-listing-group-maximum = { $field }, up to
ui-listing-groups-more = There are more groups than are shown here.
ui-listing-groups-withheld = No numbers are shown: there is more here than can be counted for you.

## The frame of every public page.
ui-shell-skip = Skip to main content
ui-shell-to-top = Back to top
ui-shell-sections = On this page
ui-shell-main-menu = Main
ui-shell-footer-menu = Footer
ui-shell-account = Account
ui-shell-administration = Administration
ui-shell-log-in = Log in
ui-shell-log-out = Log out
ui-shell-previewing = You are previewing the theme { $theme }. Only you see it, in this session.
ui-shell-end-preview = End preview
ui-shell-shared-preview = Preview of something that is not published
ui-shell-shared-preview-body = It shows the newest saved version and may still change. This link works until
ui-shell-shared-preview-end = , or until the version is published.
ui-shell-zone-announcement = Announcement
ui-shell-zone-feature = Feature
ui-shell-zone-before-content = Before content
ui-shell-zone-after-content = After content
ui-shell-zone-sidebar-start = Start sidebar
ui-shell-zone-sidebar-end = End sidebar

## Authenticator codes.
ui-qr-code = QR code for your authenticator app
ui-recovery-title = Your recovery codes
ui-recovery-intro = Keep these somewhere safe, such as a password manager. They are shown only this once. Each works once, in place of an authenticator code, if you lose your device.
ui-recovery-list = Recovery codes
ui-recovery-copied = Copied
ui-recovery-copy = Copy all

## Links in formatted text, checked in the browser (the editor and the page).
ui-link-invalid = Enter a valid address.
ui-link-scheme = Links to { $scheme }: addresses are not allowed here.
ui-link-invalid-email = Enter a valid email address.
ui-link-invalid-web = Enter a valid web address.
ui-link-relative = Links to pages of this site are not allowed here.
ui-link-unknown = Use a web address (https://…), an email address (mailto:…) or a path of this site (/…).

## JSON typed into a text area.
ui-json-object = Must be a JSON object.
ui-json-invalid = Invalid JSON: { $reason }

## A time less than a minute ago.
ui-time-just-now = just now
