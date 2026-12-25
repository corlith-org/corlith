### The Page Designer: the bar, the canvas, moving, keys, saving, and the names of parts.

admin-design-title = Design { $title }
admin-design-the-page = Page
admin-design-canvas = Page canvas
admin-design-canvas-empty-selection =
    { $count ->
        [one] The page, { $count } part. The down arrow chooses it.
       *[other] The page, { $count } parts. The down arrow chooses the first.
    }
admin-design-count =
    { $count ->
        [one] { $count } part
       *[other] { $count } parts
    }
admin-design-parts-count =
    { $count ->
        [one] { $count } part
       *[other] { $count } parts
    }

## The bar.
admin-design-close = Close the designer
admin-design-parts-panel = Parts and structure
admin-design-settings = Settings of the selected part
admin-design-devices = Screen size
admin-design-device-wide = Wide screen
admin-design-device-tablet = Tablet
admin-design-device-phone = Phone
admin-design-undo = Undo
admin-design-redo = Redo
admin-design-undo-step = Undo: { $step }
admin-design-redo-step = Redo: { $step }
admin-design-publish = Publish
admin-design-publish-more = More ways to save
admin-design-save-unpublished = Save without publishing
admin-design-discard = Discard my draft
admin-design-discard-message = Your changes since the page was last saved for everyone will be gone. This cannot be undone.
admin-design-discard-confirm = Discard it
admin-design-trail = Selected part

## Panels.
admin-design-add = Add
admin-design-structure = Structure
admin-design-structure-empty = There is nothing on the page yet.
admin-design-parts-to-add = Parts to add
admin-design-add-help = Drag a part onto the page, or press it to add it after the selected one, or inside a selected box that is empty.
admin-design-add-at = The next part goes { $place }.
admin-design-add-elsewhere = Choose another place
admin-design-content-only = You may change the words, pictures and links of this page, not its structure or its look.
admin-design-page-help = Select a part on the page to change it.
admin-design-several-help = Several parts are selected. They can be moved, duplicated and removed together.
admin-design-order = Order
admin-design-column = Column { $number }
admin-design-item-up = Move { $name } up
admin-design-item-down = Move { $name } down
admin-design-looks-of = Look of { $name }
admin-design-size-space = Size and space
admin-design-width = Width
admin-design-inner-space = Inner space
admin-design-background = Background
admin-design-add-gradient = Add a gradient
admin-design-remove-gradient = Remove the gradient
admin-design-stops = Colours of the gradient
admin-design-stop = Place of colour { $number }
admin-design-picture = Picture
admin-design-picture-point = Point that stays in sight
admin-design-point-value = { $x } % across, { $y } % down
admin-design-across = Across
admin-design-down = Down
admin-design-number-of = { $name }, number
admin-design-percent = { $value } %

## The part on the canvas.
admin-design-add-here = Add here
admin-design-add-after = Add after { $name }
admin-design-move-part = Move { $name }
admin-design-menu-of = Menu of { $name }
admin-design-width-of = Width of { $name }
admin-design-text-of = Text of { $name }

## The menu.
admin-design-menu-edit = Edit text
## The buttons under the page on a small screen: one short word each.
admin-design-quick = The selected part
admin-design-quick-add = Parts
admin-design-quick-write = Write
admin-design-quick-done = Done
admin-design-quick-up = Up
admin-design-quick-down = Down
admin-design-quick-settings = Settings
admin-design-small-note = On a small screen a part is pressed to add it after the selected one, and moved with Up and Down or its menu. Dragging out of this list needs a larger screen. A look you set is for the screen chosen above.
admin-design-menu-move = Move with the arrow keys
admin-design-menu-move-to = Move to…
admin-design-menu-up = Move up
admin-design-menu-down = Move down
admin-design-menu-add-after = Add a part after this
admin-design-menu-add-inside = Add a part inside
admin-design-menu-duplicate = Duplicate
admin-design-menu-width = Change the width
admin-design-menu-around = Select { $name } around it
admin-design-menu-remove = Remove
admin-design-key-enter = Enter
admin-design-key-delete = Delete

## "Move to…".
admin-design-move-to-title = Move { $name } to…
admin-design-move-by = Beside or inside which part?
admin-design-move-where = Where?
admin-design-move-which = Which one of them
admin-design-before = Before it
admin-design-after = After it
admin-design-inside = Inside it
admin-design-move-here = Move here

## Keys.
admin-design-keys-title = Keyboard shortcuts
admin-design-close-dialog = Close
admin-design-keys-arrows = Previous or next part of the page
admin-design-keys-in-out = Around a part, or inside it
admin-design-keys-several = Select several parts beside one another; in the structure, Space does too
admin-design-keys-edit = Edit the text, or go to the settings
admin-design-keys-up = Leave the text, then select what is around the part
admin-design-keys-move = Start moving: the arrows choose a place, Enter puts the part down, Esc returns it
admin-design-keys-nudge = Move up, down, out of a box or into one
admin-design-keys-width = Change the width with the arrows; with Shift, in larger steps
admin-design-keys-menu = Menu of the part
admin-design-keys-duplicate = Duplicate
admin-design-keys-delete = Remove
admin-design-keys-undo = Undo and redo
admin-design-keys-panels = Next or previous panel
admin-design-keys-letters = Single letters (M, W, H) are commands on the page and in the structure
admin-design-moving-help = Arrows choose a place, Enter puts it down, Esc returns it.

## Where a part is, as it is spoken.
admin-design-name-with-words = { $name } “{ $words }”
admin-design-slot-column = { $name }, column { $number }
admin-design-slot-item = { $name }, { $item }
admin-design-place-first = first in { $holder }, { $number } of { $count }
admin-design-place-after = after { $before }, in { $holder }, { $number } of { $count }
admin-design-where = { $number } of { $count } in { $holder }

## What is said when something is done.
admin-design-said-added = { $name } added { $place }
admin-design-said-add-here = Choose a part to add { $place }
admin-design-said-moved = { $name } moved { $place }
admin-design-said-stays = { $name } stays where it is
admin-design-said-no-place = There is no place in that direction
admin-design-said-removed = { $name } removed
admin-design-said-removed-now = { $name } removed. Now on { $next }
admin-design-said-duplicated = { $name } duplicated
admin-design-said-item-moved = { $name } is now { $number } of { $count }
admin-design-said-undone = Undone: { $step }
admin-design-said-redone = Done again: { $step }
admin-design-said-nothing-to-undo = Nothing to undo
admin-design-said-nothing-to-redo = Nothing to do again
admin-design-said-selected = { $name }, { $where }
admin-design-said-count =
    { $count ->
        [0] Nothing selected
        [one] { $count } part selected
       *[other] { $count } parts selected
    }
admin-design-said-page = The page
admin-design-said-moving = Moving { $name }, { $place }. Arrows choose a place, Enter puts it down, Escape returns it.
admin-design-said-place = { $place }
admin-design-said-place-passed = { $place }. Passed over: { $why }
admin-design-said-no-further = No further place in that direction. { $why }
admin-design-said-put-back = { $name } is back where it was
admin-design-said-published = Published
admin-design-said-saved = Saved without publishing

## Why something cannot be done.
admin-design-reason-missing = That part or place is no longer there.
admin-design-reason-inside-itself = A part cannot go inside itself.
admin-design-reason-holds-nothing = That part cannot hold other parts.
admin-design-reason-too-deep = Parts can be at most 8 levels deep.
admin-design-reason-too-many = A page can have at most 1,000 parts.
admin-design-reason-id-taken = A part with that id is already on the page.
admin-design-reason-other-part = That is the content of another part.
admin-design-reason-holds-parts = It still holds parts: move or remove them first.
admin-design-reason-follows = This translation shows the design of the original, so its look is changed there.
admin-design-reason-content-only = You may change the content of this page, not its structure or its look.

## The steps of the history.
admin-design-step-insert = add
admin-design-step-remove = remove
admin-design-step-move = move
admin-design-step-content = change content
admin-design-step-style = change look
admin-design-step-part = change settings
admin-design-step-page = change page settings
admin-design-step-duplicate = duplicate
admin-design-step-width = change width
admin-design-step-reorder = change order
admin-design-step-other = several changes

## Saving.
admin-design-save-changed = Not saved yet
admin-design-save-saving = Saving…
admin-design-save-publishing = Publishing…
admin-design-save-saved = Draft saved
admin-design-save-kept = Saved
admin-design-save-not = Not saved
admin-design-save-failed = Your changes are not saved.
admin-design-save-unreachable = The server could not be reached.
admin-design-save-unreadable = The server gave an answer that could not be read.
admin-design-unreachable-help = They are still here, and are sent again by themselves.
admin-design-refused-help = They are still here. Change what is named, and they are sent again.
admin-design-try-again = Try again
admin-design-signed-out = You are signed out.
admin-design-signed-out-help = Your changes are still here. Sign in in the new window, then come back: they are saved then.
admin-design-sign-in = Sign in
admin-design-elsewhere = Another window has saved a draft of this page since.
admin-design-elsewhere-help = Both are still there: the other draft on the server, yours here. Load the other draft, and yours can be had back with Undo. Keep mine, and the other draft is replaced for good.
admin-design-elsewhere-unlike = The other draft cannot be loaded in the place of yours, because only one of them follows the design of the original. Open the page in a new window to look at it.
admin-design-elsewhere-load = Load the other draft
admin-design-elsewhere-keep = Keep mine
admin-design-step-other-draft = Load the draft of another window
admin-design-said-loaded-other = The other draft is loaded. Undo brings yours back.
admin-design-said-kept-mine = Your draft is kept in the place of the other.
admin-design-changed = Someone else has changed this page.
admin-design-changed-help = Your draft is kept, but it cannot be published over theirs. Open the new version: you can then choose between it and your draft.
admin-design-changed-open = Open the new version
admin-design-leave-title = Leave without saving?
admin-design-leave-message = Your last changes could not be saved. If you leave now, they are gone.
admin-design-leave = Leave without saving

## A draft from before.
admin-design-copy-title = Continue with your draft?
admin-design-copy-from = You have changes to this page that are not published, from
admin-design-copy-conflict = Someone else has changed the page since. Publishing your draft replaces their changes.
admin-design-copy-continue = Continue with my draft
admin-design-copy-discard = Discard it

## New parts.
admin-design-new-heading = New heading
admin-design-new-text = Write something here.
admin-design-new-button = Button
admin-design-new-label = Name
admin-design-new-item = Title { $number }

## Kinds of part.
admin-design-kind-paragraph = Paragraph
admin-design-kind-heading = Heading
admin-design-kind-list = List
admin-design-kind-quote = Quote
admin-design-kind-code = Code
admin-design-kind-table = Table
admin-design-kind-image = Picture
admin-design-kind-file = File
admin-design-kind-embed = Embedded item
admin-design-kind-separator = Line
admin-design-kind-group = Group
admin-design-kind-columns = Columns
admin-design-kind-box = Box
admin-design-kind-spacer = Space
admin-design-kind-button = Button
admin-design-kind-icon = Icon
admin-design-kind-icon-list = Icon list
admin-design-kind-video = Video
admin-design-kind-audio = Sound
admin-design-kind-shape-text = Text on a line
admin-design-kind-notice = Notice
admin-design-kind-tabs = Tabs
admin-design-kind-accordion = Accordion
admin-design-kind-slides = Slides
admin-design-kind-flip = Flip box
admin-design-kind-side-panel = Side panel
admin-design-kind-hint = Hint
admin-design-kind-counter = Counter
admin-design-kind-progress = Progress
admin-design-kind-rating = Rating
admin-design-kind-countdown = Countdown
admin-design-kind-chart = Chart
admin-design-kind-gallery = Gallery
admin-design-kind-compare = Picture comparison
admin-design-kind-map = Map
admin-design-kind-listing = Listing
admin-design-kind-menu = Menu
admin-design-kind-terms = Terms
admin-design-kind-search = Search
admin-design-kind-trail = Trail
admin-design-kind-site = Site identity
admin-design-kind-item = Field of the item
admin-design-kind-piece = Piece
admin-design-kind-changing-text = Changing text

admin-design-live-looking = Being looked up…
admin-design-live-nothing = Visitors see nothing here now.
