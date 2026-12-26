### The public site's pages.

site-by = By { $owner }
site-entity-description = { $subtype } on { $site }: { $title }
site-entity-description-owner = { $subtype } by { $owner } on { $site }: { $title }
site-home-description = The latest content from { $site }.
site-home-empty = Nothing has been published yet.

## Terms.
site-term-description = { $set }: { $term } on { $site }
site-term-below = Terms below { $term }
site-term-filed = Filed under { $term }
site-term-empty = Nothing is filed under this term yet.

## Listings.
site-listing-filter = Filter { $title }
site-listing-order = Order
site-listing-default = Default
site-listing-any = Any
site-listing-several = Separate several values with commas.

## Search.
site-search-results = Results
site-search-none = Nothing was found. Try other or fewer words.
site-search-prompt = Type one or more words of three letters or more; every word must be found.
site-search-throttled = You searched very often. Please wait { $seconds ->
    [one] { NUMBER($seconds, useGrouping: "false") } second
   *[other] { NUMBER($seconds, useGrouping: "false") } seconds
  }, then search again.

## Error pages.
site-error-403 = Access denied
site-error-404 = Page not found
site-error-419 = Page expired
site-error-429 = Too many requests
site-error-500 = Server error
site-error-503 = Service unavailable
site-error-other = Something went wrong
site-error-none = No response from the server
site-error-status = Error { NUMBER($status, useGrouping: "false") }
site-error-home = Go to the home page
site-card-description = { $name } on { $site }

## A signed-in person's own area.
site-account-title = Your account
site-account-description = Your own pages on { $site }.
site-account-address = Your email address:
site-account-address-manage = Confirm or change your address
site-account-empty = There is nothing for you here yet.

## A page a plugin closed.
site-closed-title = This page is not open to everyone
site-closed-body = You cannot see this page at the moment.
site-closed-password = Enter the password
site-closed-sign-in = Sign in
