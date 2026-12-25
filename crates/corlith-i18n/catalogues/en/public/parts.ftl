### Parts of designed pages.

parts-new-tab = (opens in a new tab)
parts-larger = Show larger
parts-picture-of = { NUMBER($at, useGrouping: "false") } of { NUMBER($total, useGrouping: "false") }
parts-more = Show more
parts-play = Play
parts-pause = Pause
parts-close-video = Pause the video and put it back
parts-entry-next = Next entry
parts-entry-previous = Previous entry
parts-watch = Watch on { $name }
parts-download = Download { $name }
parts-map = Open the map
parts-compare = Share of “{ $label }” shown
parts-read-more = Read more
parts-menu = Menu
parts-menu-below = More under “{ $title }”
parts-term-count = { $count ->
    [one] , { NUMBER($count, useGrouping: "false") } item
   *[other] , { NUMBER($count, useGrouping: "false") } items
}
parts-copy = Copy
parts-copied = Copied
parts-marked = Marked. Copy it with the keyboard or the menu.
parts-carousel = carousel
parts-slide = slide
parts-slide-at = { $title } ({ NUMBER($at, useGrouping: "false") } of { NUMBER($total, useGrouping: "false") })
parts-turn = Turn over
parts-rating = { $value } out of { $of }
parts-go-on = Continue
parts-days =
    { $count ->
        [one] day
       *[other] days
    }
parts-hours =
    { $count ->
        [one] hour
       *[other] hours
    }
parts-minutes =
    { $count ->
        [one] minute
       *[other] minutes
    }
parts-seconds =
    { $count ->
        [one] second
       *[other] seconds
    }
