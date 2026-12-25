### The Page Designer’s tools: adding, the structure, the clipboard, finding, history, preferences and problems.

## The add list.
admin-design-group-favourites = Favourites
admin-design-group-common = Common
admin-design-group-layout = Layout
admin-design-group-text = Words
admin-design-group-inside = With parts inside
admin-design-group-values = Numbers and time
admin-design-group-site = From the site
admin-design-group-packages = From packages
admin-design-add-find = Find a part
admin-design-add-found =
    { $count ->
        [0] No part is called that
        [one] { $count } part found
       *[other] { $count } parts found
    }
admin-design-add-results = Parts found
admin-design-favourite = Favourite: { $name }
admin-design-words-heading = title headline
admin-design-words-paragraph = text words
admin-design-words-image = image photo
admin-design-words-button = link call to action
admin-design-words-box = container section frame
admin-design-words-columns = grid side by side
admin-design-words-spacer = gap distance
admin-design-words-separator = divider rule separator
admin-design-words-list = bullets numbered points
admin-design-words-icon-list = bullets ticks features icons
admin-design-words-quote = citation testimonial
admin-design-words-notice = alert message warning
admin-design-words-accordion = questions answers toggle
admin-design-words-slides = carousel slider
admin-design-words-hint = tooltip
admin-design-words-side-panel = drawer popup
admin-design-words-rating = stars review
admin-design-words-chart = graph pie bars
admin-design-words-trail = breadcrumb
admin-design-words-site = logo name slogan
admin-design-new-before = We make
admin-design-new-word = word { $number }

## A new picture.
admin-design-picture-title = Add a picture
admin-design-picture-file = Picture file
admin-design-picture-alt = What the picture shows
admin-design-picture-alt-help = Read out to people who cannot see it, and shown when it does not load.
admin-design-picture-choose = Choose a picture file first.
admin-design-picture-alt-needed = Say in a few words what the picture shows.
admin-design-picture-add = Add the picture

## The structure.
admin-design-structure-find = Find in the structure
admin-design-structure-found =
    { $count ->
        [0] Nothing on the page has these words
        [one] { $count } part found
       *[other] { $count } parts found
    }
admin-design-open-all = Open all
admin-design-close-all = Close all
admin-design-said-all-open = All parts are open
admin-design-said-all-closed = All parts are closed
admin-design-name-of = Name of { $name }
admin-design-said-renamed = The part is now called { $name }
admin-design-hide-here = Hide while editing
admin-design-show-here = Show while editing
admin-design-hide-or-show = Hide or show while editing
admin-design-hidden-here = hidden while editing
admin-design-said-hidden = { $name } hidden while you edit. Visitors still see it.
admin-design-said-shown = { $name } shown again
admin-design-hidden-count =
    { $count ->
        [one] { $count } part is hidden here; visitors still see it.
       *[other] { $count } parts are hidden here; visitors still see them.
    }
admin-design-show-all = Show all
admin-design-sign-motion = Moves when it appears
admin-design-sign-position = Placed freely
admin-design-sign-conditions = Shown only to some visitors
admin-design-sign-device = Hidden on some screens

## Copying and pasting.
admin-design-menu-copy = Copy
admin-design-menu-cut = Cut
admin-design-menu-paste = Paste after this
admin-design-menu-copy-look = Copy the look
admin-design-menu-reset-look = Reset the look
admin-design-menu-rename = Rename
admin-design-copy-page = Copy the whole page
admin-design-empty-page = Empty the page
admin-design-said-emptied = The page is empty. Undo brings its parts back.
admin-design-said-copied = { $name } copied
admin-design-said-copied-page = The whole page is copied
admin-design-said-cut = { $name } cut
admin-design-said-copy-keys = The browser did not allow copying from here. Press Ctrl or ⌘ and C.
admin-design-said-paste-keys = The browser did not allow pasting from here. Press Ctrl or ⌘ and V.
admin-design-said-pasted = { $name } pasted { $place }
admin-design-said-pasted-plain = { $name } pasted as plain text { $place }
admin-design-said-paste-empty = There is nothing to paste.
admin-design-said-paste-nothing = Nothing of this can be put on the page.
admin-design-said-paste-large = This is too much to paste in one go. Paste it in smaller pieces.
admin-design-said-paste-newer = This was copied on a site with a newer Corlith, and cannot be read here.
admin-design-said-left-out = Left out: { $what }
admin-design-paste-note = What was pasted
admin-design-paste-keep = Keep headings, lists, bold and links
admin-design-paste-plain = Use plain text
admin-design-close-note = Close this note
admin-design-said-look-copied = Look of { $name } copied
admin-design-said-look-where = Select the part that is to have the look, then paste.
admin-design-said-look-pasted = { $name } has the copied look, as far as it fits
admin-design-said-look-none = It has no look of its own.
admin-design-said-look-reset = { $name } has the theme’s look again
admin-design-place-of = Place for { $kind }
admin-design-place-of-words = Place for { $kind }: { $words }
admin-design-left-scripts =
    { $count ->
        [one] { $count } script or style
       *[other] { $count } scripts or styles
    }
admin-design-left-embeds =
    { $count ->
        [one] { $count } embedded page or player
       *[other] { $count } embedded pages or players
    }
admin-design-left-fields =
    { $count ->
        [one] { $count } form field or button
       *[other] { $count } form fields or buttons
    }
admin-design-left-hidden =
    { $count ->
        [one] { $count } hidden text
       *[other] { $count } hidden texts
    }
admin-design-left-deep =
    { $count ->
        [one] { $count } piece nested too deeply
       *[other] { $count } pieces nested too deeply
    }
admin-design-left-pictures =
    { $count ->
        [one] { $count } picture (add it from your computer)
       *[other] { $count } pictures (add them from your computer)
    }
admin-design-left-links =
    { $count ->
        [one] { $count } link that cannot be used here
       *[other] { $count } links that cannot be used here
    }
admin-design-left-parts =
    { $count ->
        [one] { $count } part this page cannot have
       *[other] { $count } parts this page cannot have
    }
admin-design-left-places =
    { $count ->
        [one] { $count } file or list of the other site (an empty box holds its place)
       *[other] { $count } files or lists of the other site (empty boxes hold their places)
    }
admin-design-left-settings =
    { $count ->
        [one] { $count } setting that does not exist here
       *[other] { $count } settings that do not exist here
    }
admin-design-left-columns =
    { $count ->
        [one] { $count } column of a table, beyond the 8 a table can have
       *[other] { $count } columns of tables, beyond the 8 a table can have
    }
admin-design-left-cut =
    { $count ->
        [one] { $count } text shortened, because it was too long
       *[other] { $count } texts shortened, because they were too long
    }
admin-design-left-characters =
    { $count ->
        [one] { $count } invisible character
       *[other] { $count } invisible characters
    }
admin-design-left-marks =
    { $count ->
        [one] { $count } text style this page does not allow
       *[other] { $count } text styles this page does not allow
    }
admin-design-left-levels =
    { $count ->
        [one] { $count } level of a list
       *[other] { $count } levels of lists
    }
admin-design-left-looks = colours, fonts and sizes

## The finder.
admin-design-find = Find anything
admin-design-find-keys = Find anything ({ $keys })
admin-design-find-label = Find a part, a command or a page
admin-design-find-results = What was found
admin-design-find-count =
    { $count ->
        [0] Nothing found
        [one] { $count } result
       *[other] { $count } results
    }
admin-design-find-parts = On this page
admin-design-find-commands = Commands
admin-design-find-add = Add
admin-design-find-content = Other content
admin-design-find-admin = Administration
admin-design-find-add-one = Add { $name }
admin-design-find-to-add = Parts to add
admin-design-find-device = Screen size: { $name }
admin-design-find-content-failed = Other content could not be searched.

## History and versions.
admin-design-history = History
admin-design-side-close = Close { $name }
admin-design-history-session = This session
admin-design-history-opened = Opened the designer
admin-design-history-undone = undone
admin-design-step-of = { $step }: { $name }
admin-design-said-went = Back at: { $step }
admin-design-versions = Saved versions
admin-design-versions-help = Choose a version to look at it, to compare it and to bring it back.
admin-design-versions-none = No version has been saved yet.
admin-design-versions-loading = Loading…
admin-design-versions-missing = Saved versions cannot be shown here yet.
admin-design-versions-signed-out = You are signed out. Sign in again to see the saved versions.
admin-design-versions-unreachable = The saved versions could not be loaded.
admin-design-versions-newer = This version was made with a newer designer, and cannot be shown here.
admin-design-versions-unreadable = This version cannot be read.
admin-design-versions-all = All versions
admin-design-version-of = Version of { $when }
admin-design-version-present = Your present work
admin-design-version-current = Live
admin-design-version-pending = Waiting
admin-design-version-nobody = Unknown author
admin-design-compare-with = Compare with
admin-design-compare-shown = Shown on the page
admin-design-compare-count =
    { $count ->
        [0] No differences
        [one] { $count } difference
       *[other] { $count } differences
    }
admin-design-comparing = { $version }: to look at, not to change
admin-design-change-added = added
admin-design-change-removed = removed
admin-design-change-inside =
    { $count ->
        [one] { $how }, with { $count } part inside
       *[other] { $how }, with { $count } parts inside
    }
admin-design-change-content = content changed
admin-design-change-look = look changed
admin-design-change-settings = settings changed
admin-design-change-moved = moved
admin-design-change-page = Settings of the page changed
admin-design-restore = Bring this version back
admin-design-restore-title = Bring this version back?
admin-design-restore-message = It takes the place of your present work on the page. Undo brings your present work back, and visitors see nothing of it until you publish.
admin-design-restore-message-follows = Its parts take the place of your present work; the look stays that of the original. Undo brings your present work back, and visitors see nothing of it until you publish.
admin-design-said-restored = { $version } is on the page. Undo brings your work back.

## More steps of the history.
admin-design-step-cut = cut
admin-design-step-paste = paste
admin-design-step-look = paste look
admin-design-step-look-reset = reset look
admin-design-step-rename = rename
admin-design-step-restore = bring back a version

## More keys.
admin-design-keys-clipboard = Copy, cut and paste parts; with nothing selected, copy the page
admin-design-keys-hide = Hide the part while editing, or show it
admin-design-keys-rename = Rename the part, in the structure
admin-design-keys-find = Find a part, a command or a page

## Preferences.
admin-design-prefs = Preferences
admin-design-prefs-scheme = Colours of the editor
admin-design-prefs-scheme-system = As the computer
admin-design-prefs-scheme-light = Light
admin-design-prefs-scheme-dark = Dark
admin-design-prefs-side = Parts and structure
admin-design-prefs-side-start = Before the page
admin-design-prefs-side-end = After the page
admin-design-prefs-width = Width of that panel
admin-design-prefs-width-narrow = Narrow
admin-design-prefs-width-usual = Usual
admin-design-prefs-width-wide = Wide
admin-design-prefs-work = While editing
admin-design-prefs-guides = Show the outlines of boxes and columns
admin-design-prefs-faint = Draw hidden parts faintly instead of not at all
admin-design-prefs-keep = Keep headings, lists, bold and links when pasting
admin-design-prefs-reset = Usual settings
admin-design-prefs-kept = Kept for your account in this browser.

## Problems.
admin-design-problems = Problems
admin-design-problems-count =
    { $count ->
        [0] No problems
       *[other] Problems: { $count }
    }
admin-design-problems-none = No problems found on this page.
admin-design-problems-help = Press a problem to go to its part. Contrast is checked for the screen size that is shown.
admin-design-problems-errors = To put right ({ $count })
admin-design-problems-warnings = Better to change ({ $count })
admin-design-problems-notes = Good to know ({ $count })
admin-design-problem-picture-words = This picture has no words for people who cannot see it.
admin-design-fix-picture-words = Write in its settings what the picture shows.
admin-design-problem-picture-name = The words for this picture are a file name: “{ $words }”.
admin-design-problem-icon-link = This icon is a link, but nothing says where it leads.
admin-design-fix-icon-link = Write in its settings where the link leads.
admin-design-problem-contrast = These words are hard to read: their contrast is { $ratio } to 1, and { $needed } is needed.
admin-design-fix-contrast = Make the words darker or the background lighter, or the other way round.
admin-design-problem-contrast-unknown = These words are over a picture or an effect, so their contrast cannot be measured.
admin-design-fix-contrast-unknown = Look whether they can be read everywhere, also on a phone. A plain colour behind them always helps.
admin-design-problem-heading-skipped = This heading has level { $level } after one of level { $before }: a level is skipped.
admin-design-fix-heading-skipped = Give it level { $wanted }. How large it is can be set apart from its level.
admin-design-problem-heading-first = The first heading of the page has level { $level }.
admin-design-fix-heading-first = Give it level { $wanted }: the title of the page itself is level 1.
admin-design-problem-heading-main = This is a second main heading: the title of the page is one already.
admin-design-fix-heading-main = Give it level 2.
admin-design-problem-heading-empty = This heading has no words.
admin-design-fix-heading-empty = Write the heading, or remove the part.
admin-design-problem-link-nowhere = This button or link leads nowhere.
admin-design-fix-link-nowhere = Choose in its settings where it leads.
admin-design-problem-link-wordless = This button or link has no words.
admin-design-fix-link-wordless = Write what happens when it is pressed.
admin-design-problem-link-anchor = This link leads to “{ $name }”, and no part of the page has that anchor.
admin-design-fix-link-anchor = Choose another target, or give the part it should lead to that anchor.
admin-design-problem-empty-words = There are no words here.
admin-design-fix-empty-words = Write something, or remove the part.
admin-design-problem-empty-box = There is nothing in this part.
admin-design-fix-empty-box = Add a part inside, or remove it. For distance alone there is the part “Space”.
admin-design-problem-empty-panel = “{ $name }” has nothing inside.
admin-design-fix-empty-panel = Add a part inside, or remove it.
admin-design-problem-piece-gone = This part is of the package “{ $package }”, which is not on the site any more. Visitors do not see it.
admin-design-fix-piece-gone = Install the package again, or remove the part.
admin-design-problem-table-head = This table has no heading row.
admin-design-fix-table-head = Turn on the heading row in its settings, so that each value can be told apart when it is read out.
admin-design-problem-captions = This video has no captions.
admin-design-fix-captions = Add a file with captions in its settings. People who cannot hear it need them.
admin-design-problem-small-gone = The second picture is for the screen “{ $name }”, which the site no longer has. It is never shown.
admin-design-fix-small-gone = Choose another screen for it in its settings.
admin-design-problem-loads-first = More than two pictures are to be loaded before others. None of them comes sooner for it.
admin-design-fix-loads-first = Keep it for the one or two pictures that are seen first.
admin-design-problem-film-picture = A film is behind this part, but no picture for people who see it standing still.
admin-design-fix-film-picture = Choose a picture to show in its place. It is seen while the film loads, without scripts, and by people who asked for less motion.
admin-design-problem-anchor-twice = Another part has the anchor “{ $name }” too.
admin-design-fix-anchor-twice = Give one of the two another name.
admin-design-problem-look-refused = Something in the look of this part cannot be used, so the page cannot be saved.
admin-design-fix-look-refused = Reset its look from its menu, and set it anew.
admin-design-problem-order = This part is shown at another place than where it is read out.
admin-design-fix-order = Move the part itself where it can be, instead of changing only where it is shown.
admin-design-problem-hidden-device = This part is hidden on some screens.
admin-design-fix-hidden-device = Make sure that nobody misses anything needed there.
admin-design-problem-hidden-everywhere = This part is hidden on every screen: nobody sees it.
admin-design-fix-hidden-everywhere = Show it on one of the screens, or remove it.
admin-design-problem-too-many-entries = All listings of a page show at most { $most } entries together. Of the { $all } here visitors see { $shown }.
admin-design-fix-too-many-entries = Show fewer entries here or in the listings before it, or lead to the listing’s own page.
admin-design-problem-too-many-counts = One page counts the items of at most { $most } terms. This list is shown without its numbers.
admin-design-fix-too-many-counts = Turn the numbers off here or in a list before it.
admin-design-problem-too-large =
    { $what ->
        [parts] The page has too many parts to be saved.
        [looks] The looks of the page are too large to be saved.
       *[bytes] The page is too large to be saved.
    }
admin-design-problem-nearly-large =
    { $what ->
        [parts] The page has { $share } % of the parts it can have.
        [looks] The looks of the page have { $share } % of the size they can have.
       *[bytes] The page has { $share } % of the size it can have.
    }
admin-design-fix-too-large = Remove parts that are not needed, or make two pages of it.

## Ready-made sections and pages.
admin-design-add-what = What to add
admin-design-add-parts = Parts
admin-design-add-sections = Sections
admin-design-sections-find = Find a section
admin-design-sections-help = Press a section to put it below the selected one, or drag it to its place.
admin-design-sections-found =
    { $count ->
        [one] { $count } section found
       *[other] { $count } sections found
    }
admin-design-starters-openings = Openings
admin-design-starters-story = Your story
admin-design-starters-offer = What you offer
admin-design-starters-trust = What others say
admin-design-starters-act = Answers and next steps
admin-design-section-opening = Words beside a picture
admin-design-section-title-in-the-middle = Title in the middle
admin-design-section-offer-first = Card on a wide picture
admin-design-section-picture-and-words = Picture and words
admin-design-section-wide-picture = Wide picture and a longer text
admin-design-section-believe = Three things you believe in
admin-design-section-people = Three people
admin-design-section-reasons = Three reasons
admin-design-section-offer = Four services
admin-design-section-prices = Three prices
admin-design-section-steps = Three steps
admin-design-section-others-say = Three quotes
admin-design-section-large-quote = One large quote
admin-design-section-numbers = Three numbers
admin-design-section-questions = Questions and answers
admin-design-section-call = A call in colour
admin-design-step-starter = Ready-made section or page
admin-design-start-title = Start from a page
admin-design-start-help = Each is shown as it looks on this site. Its words say what to write in their place, and all of it can be changed.
admin-design-start-there = There is something on this page
admin-design-start-there-help = Put “{ $name }” below what is there, or in its place? Undo brings everything back either way.
admin-design-start-below = Put it below
admin-design-start-replace = Replace everything
admin-design-starter-coming = Bringing it in…
admin-design-starter-added = { $name } put in. Its words and pictures are examples.
admin-design-starter-no-pictures = Its pictures could not be brought in: { $why }
admin-design-starter-note = What was put in
admin-design-examples = Examples left
admin-design-examples-count = Examples: { $count }
admin-design-examples-show = Show the examples
admin-design-examples-none = No example words, numbers or pictures are left.
admin-design-examples-help = These came with a ready-made section or page and were not changed. Press one to go to it.
admin-design-examples-title =
    { $count ->
        [one] { $count } example is still on this page
       *[other] { $count } examples are still on this page
    }
admin-design-examples-claims = Visitors would take these as true ({ $count })
admin-design-examples-numbers = Numbers to fill in ({ $count })
admin-design-examples-pictures = Example pictures ({ $count })
admin-design-examples-words = Example words ({ $count })
admin-design-examples-drawing = A drawing behind this part
admin-design-examples-publish = Publish anyway
admin-design-examples-go-on = Go on editing
admin-design-examples-links = Buttons that lead nowhere yet ({ $count })
admin-design-examples-in = { $name } in “{ $section }”
admin-design-examples-in-number = { $name } in section { $number } of { $count }
admin-design-starters-visit = Where and when
admin-design-starters-reading = For reading
admin-design-section-one-offer = One offer, and one button
admin-design-section-event-opening = Opening for an event
admin-design-section-article-opening = Opening of an article
admin-design-section-opening-soon = Opening soon
admin-design-section-is-it-for-you = For whom it is, and for whom not
admin-design-section-selected-work = Four pieces of work
admin-design-section-one-piece-of-work = One piece of work, closely
admin-design-section-ways-to-reach-us = Address, telephone and e-mail
admin-design-section-way-there-and-hours = Opening hours beside a picture
admin-design-section-when-and-where = When, where and for whom
admin-design-section-programme = Programme with times
admin-design-section-guests = Three guests
admin-design-section-long-read = Text of an article
admin-design-section-who-wrote-it = About the author
admin-design-section-questions-by-topic = Questions by topic
admin-design-starter-contact = Contact
admin-design-starter-article = Article
admin-design-starter-landing = One offer
admin-design-starter-soon = Opening soon
admin-design-starter-portfolio = Our work
admin-design-starter-event = Event
admin-design-starter-questions = Questions and answers

# What the site keeps for its designers

admin-design-own = Kept here
admin-design-own-pages = Kept pages
admin-design-start-ready = Ready-made
admin-design-own-none = Nothing is kept yet. “Keep for later” in the menu of a part keeps it here for every page.
admin-design-own-again = Try again
admin-design-own-styled = With the look it was kept with
admin-design-own-added = { $name } put in.
admin-design-own-keep = Keep for later…
admin-design-own-keep-help = Everybody who designs pages here can put it in. What is on this page stays as it is.
admin-design-own-keep-page = Keep the page as a start for others…
admin-design-own-keep-page-help = All of this page as it is now, with its look, to begin other pages with.
admin-design-own-keep-do = Keep
admin-design-own-name = Name
admin-design-own-category = Category (may be left out)
admin-design-own-kept = “{ $name }” is kept.
admin-design-own-rename = Rename
admin-design-own-rename-one = Rename “{ $name }”
admin-design-own-rename-help = Pages that have it already do not change.
admin-design-own-renamed = It is called “{ $name }” now.
admin-design-own-remove = Remove
admin-design-own-remove-one = Remove “{ $name }”
admin-design-own-remove-help = It can no longer be put in. Pages that have it keep it.
admin-design-own-removed = “{ $name }” is no longer kept.
admin-design-own-take-out = Save as file
admin-design-own-take-out-one = Save “{ $name }” as a file
admin-design-own-take-out-all =
    { $count ->
        [one] Save it as a file
       *[other] Save { $count } in one file
    }
admin-design-own-taken-out =
    { $count ->
        [one] Saved as a file.
       *[other] { $count } saved in one file.
    }
admin-design-own-take-in = Bring in from a file
admin-design-own-taken-in =
    { $count ->
        [one] It is kept here now.
       *[other] { $count } are kept here now.
    }
admin-design-own-file-title = What this file holds
admin-design-own-file-keep =
    { $count ->
        [one] Keep it
       *[other] Keep all { $count }
    }
admin-design-own-file-none = This file holds no sections or pages of the designer.
admin-design-own-file-large = This file is too large.
admin-design-own-file-skipped =
    { $count ->
        [one] One entry cannot be used here.
       *[other] { $count } entries cannot be used here.
    }
admin-design-own-is-page = (whole page)
admin-design-own-is-section = (section)
admin-design-own-look-keep = Use this look for every new part: { $kind }
admin-design-own-look-kept = New parts of this kind start with this look now: { $kind }.
admin-design-own-look-forget = New parts as the theme has them: { $kind }
admin-design-own-look-gone = New parts of this kind look as the theme has them again: { $kind }.

# Which parts are offered, and where they are used

admin-design-site-parts = Parts on offer
admin-design-parts-off-help = A part without a tick is no longer in the list of parts. Pages that have it keep it.
admin-design-parts-count-now = Count where parts are used
admin-design-parts-counted =
    { $pages ->
        [one] One page looked at.
       *[other] { $pages } pages looked at.
    }
admin-design-parts-unused = Not used
admin-design-parts-used =
    { $pages ->
        [one] { $parts } on one page
       *[other] { $parts } on { $pages } pages
    }
admin-design-parts-more =
    { $count ->
        [one] and one more page
       *[other] and { $count } more pages
    }
admin-design-parts-off-unused =
    { $count ->
        [one] Take the unused one off the list…
       *[other] Take { $count } unused ones off the list…
    }
admin-design-parts-off-do = Take them off
admin-design-broken =
    { $count ->
        [one] One page has problems
       *[other] { $count } pages have problems
    }
admin-design-wrong-unreadable = It cannot be read.
admin-design-wrong-newer = It was designed with a newer version of Corlith.
admin-design-wrong-not-compiled = Its design cannot be shown.
admin-design-wrong-file = A file it shows is gone.
admin-design-wrong-piece = A plugin whose part it has does not run.
admin-design-wrong-item = An item it shows or links to is gone.
admin-design-weight = This page: { $parts } of { $most } parts, { $size } of { $limit } KB
admin-design-weight-files =
    { $count ->
        [one] One file, { $size } KB in the library. Visitors get pictures in the size of their screen.
       *[other] { $count } files, together { $size } KB in the library. Visitors get pictures in the size of their screen.
    }
