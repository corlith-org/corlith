### Listings: saved queries over content.

## The form of a listing.
admin-listings-form-new-title = New listing
admin-listings-form-description = What the listing selects, how it orders and pages, what visitors may change and where it is shown.
admin-listings-form-back = All listings
admin-listings-form-basics = The listing
admin-listings-form-name = Key
admin-listings-form-name-help = Lower case letters, digits and underscores. It cannot be changed later.
admin-listings-form-label = Name shown
admin-listings-form-about = Description (for site builders)
admin-listings-form-entity-type = Items of
admin-listings-form-subtypes = Content types
admin-listings-form-criteria = Criteria
admin-listings-form-order = Order and pages
admin-listings-form-page-size = Results a page
admin-listings-form-paging = Pages
admin-listings-form-paging-pages = Numbered pages
admin-listings-form-paging-none = One page only
admin-listings-form-visitors = What visitors may change
admin-listings-form-visitor-filters = Visitor filters
admin-listings-form-visitor-sorts = Visitor sort orders
admin-listings-form-parameter = Value from the page address
admin-listings-form-parameter-none = None
admin-listings-form-parameter-term = A term (its id after the page path)
admin-listings-form-parameter-author = An author (an account id after the page path)
admin-listings-form-parameter-field = Term field
admin-listings-form-required = Required (the page without a value is not found)
admin-listings-form-show = How results are shown
admin-listings-form-style = Each result
admin-listings-form-style-presentation = Through a presentation
admin-listings-form-style-fields = As chosen fields
admin-listings-form-presentation = Presentation
admin-listings-form-fields = Fields
admin-listings-form-fields-of = Fields of the items in “{ $reference }”
admin-listings-form-groups = Groups
admin-listings-form-layout = Layout
admin-listings-form-table = Table
admin-listings-form-list = List
admin-listings-form-empty-text = Text when nothing matches
admin-listings-form-page = Public page
admin-listings-form-has-page = The listing has a page
admin-listings-form-path = Path
admin-listings-form-page-title = Page title
admin-listings-form-page-description = Page description
admin-listings-form-noindex = Ask search engines not to index it
admin-listings-form-breadcrumbs = Name this page in the breadcrumbs of the items it lists
admin-listings-form-feed = Feed
admin-listings-form-feed-none = None
admin-listings-form-api = Readable through the web API
admin-listings-form-save = Save the listing
admin-listings-form-problems = Problems
admin-listings-form-choose = Choose…
admin-listings-form-edit-title = Listing: { $label }

## The list of listings.
admin-listings-title = Listings
admin-listings-description = Saved queries over content, each with its own page, feed, pieces and web API reads. Every visitor sees only the items they may view.
admin-listings-add = New listing
admin-listings-full = A site has at most { NUMBER($max, useGrouping: "false") } listings.
admin-listings-empty = There are no listings yet.
admin-listings-no-page = No page
admin-listings-listing = Listing
admin-listings-key = Key
admin-listings-content-types = Content types
admin-listings-page = Page
admin-listings-api = Web API
admin-listings-delete = Delete the listing { $label }
admin-listings-delete-title = Delete the listing { $label }?
admin-listings-delete-message = Its page, feed and pieces stop showing anything. Placements naming it leave it out.

## The criteria and sort editors.
admin-listings-editor-match = Which must hold
admin-listings-editor-all = All of them
admin-listings-editor-any = Any of them
admin-listings-editor-add-condition = Add a condition
admin-listings-editor-add-condition-to = Add a condition to group { $group }
admin-listings-editor-add-group = Add a group
admin-listings-editor-add-group-to = Add a group to group { $group }
admin-listings-editor-remove = Remove
admin-listings-editor-remove-condition = Remove condition { $number }
admin-listings-editor-remove-group = Remove group { $number }
admin-listings-editor-on = About
admin-listings-editor-field = Field
admin-listings-editor-op = Comparison
admin-listings-editor-value = Value
admin-listings-editor-value-list = Values (comma-separated)
admin-listings-editor-days = Days
admin-listings-editor-choose = Choose…
admin-listings-editor-page-language = The page's language
admin-listings-editor-condition = Condition { $number }
admin-listings-editor-group = Group { $number }
admin-listings-editor-full = At most { NUMBER($max, useGrouping: "false") } criteria.
admin-listings-editor-sort-by = Order by
admin-listings-editor-descending = Descending
admin-listings-editor-add-sort = Add a sort key
admin-listings-editor-remove-sort = Remove sort key { $number }
admin-listings-editor-sort-key = Sort key { $number }
admin-listings-editor-filter-key = Address key
admin-listings-editor-filter-label = Label
admin-listings-editor-default-filter-label = Search
admin-listings-editor-default-sort-label = Newest
admin-listings-editor-choices = Choices (one a line: value, or value: label)
admin-listings-editor-add-filter = Add a visitor filter
admin-listings-editor-remove-filter = Remove the filter { $key }
admin-listings-editor-add-visitor-sort = Add a visitor sort
admin-listings-editor-remove-visitor-sort = Remove the sort { $key }
admin-listings-editor-whose = Whose
admin-listings-editor-itself = The listed item
admin-listings-editor-sort-through = { $reference } – { $field }

## Groups of the items.
admin-listings-groups-has = Show groups of the items first
admin-listings-groups-help = The page and its piece show the groups with their figures. A group leads to its items if visitors may filter by the same field, or if the page address takes it. Only items a visitor may view are counted.
admin-listings-groups-field = Group by
admin-listings-groups-no-field = These content types have no field to group by: it takes a reference, or a short text, number or yes-or-no field with one value.
admin-listings-groups-totals = Figures of each group
admin-listings-groups-total = Figure { $number }
admin-listings-groups-of = Of the field
admin-listings-groups-add-total = Add a figure
admin-listings-groups-remove-total = Remove figure { $number }
admin-listings-groups-order = Order of the groups
admin-listings-groups-by-name = By name
admin-listings-groups-by-count = By number of items
admin-listings-groups-limit = Most groups shown
admin-listings-groups-figure-count = Number of items
admin-listings-groups-figure-sum = Sum
admin-listings-groups-figure-average = Average
admin-listings-groups-figure-minimum = Smallest or earliest
admin-listings-groups-figure-maximum = Largest or latest

## Labels of properties and comparisons.
admin-listings-on-title = Title
admin-listings-on-published = Published
admin-listings-on-author = Author
admin-listings-on-created = Created
admin-listings-on-updated = Changed
admin-listings-on-language = Language
admin-listings-on-field = A field
admin-listings-op-eq = is
admin-listings-op-ne = is not
admin-listings-op-in = is one of
admin-listings-op-contains = contains
admin-listings-op-gt = after / more than
admin-listings-op-gte = from / at least
admin-listings-op-lt = before / less than
admin-listings-op-lte = until / at most
admin-listings-op-is-null = is empty
admin-listings-op-is-not-null = is not empty
admin-listings-op-within-days = within the last days
admin-listings-op-upcoming = is still to come

## The preview.
admin-listings-preview-heading = Preview
admin-listings-preview-intro = The first page as you would see it.
admin-listings-preview-loading = Loading the preview…
admin-listings-preview-problems = Fix these to see results:
admin-listings-preview-unavailable = This listing shows nothing: { $why }.
admin-listings-preview-failed = The preview could not be loaded.
admin-listings-preview-none = Nothing matches.
admin-listings-preview-more = More results follow on later pages.
admin-listings-preview-partial = Not all of the items that references lead to were looked at, since access rules decide on them one by one: the others count as not referenced.
admin-listings-preview-groups = Once a visitor chooses a group, its items are shown:
admin-listings-preview-checked = No total is shown: access rules decide item by item.
admin-listings-preview-count = { $total ->
    [one] 1 result
   *[other] { NUMBER($total, useGrouping: "false") } results
}

admin-listings-feed-atom = Atom
admin-listings-feed-rss = RSS
