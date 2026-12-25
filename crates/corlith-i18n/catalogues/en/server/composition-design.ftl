### Problems found in a designed composition, and what is lost when a design is given up.

## Which part, or the page as a whole.
composition-design-where = { $place ->
    [page] the page
   *[part] part { $index } ({ $kind })
}

composition-design-bad-part = part { $at }: is not a valid part (an unknown kind or attribute, or a value of the wrong type)
composition-part-designed-only = part { $index } ({ $kind }): uses something only fields with a design offer

## The contents of a part. $at names the attribute.
composition-kind-text-needed = part { $index } ({ $kind }): `{ $at }` needs text of 1 to { $max } characters without control characters
composition-kind-text-long = part { $index } ({ $kind }): `{ $at }` is longer than { $max } characters or contains control characters
composition-kind-number = part { $index } ({ $kind }): `{ $at }` must be a number from { NUMBER($min, useGrouping: "false") } to { NUMBER($max, useGrouping: "false") }
composition-kind-count = part { $index } ({ $kind }): `{ $at }` must have { $min } to { $max } entries
composition-kind-name = part { $index } ({ $kind }): `{ $at }` holds something that is not a valid name
composition-kind-twice = part { $index } ({ $kind }): `{ $at }` holds something twice
composition-kind-time = part { $index } ({ $kind }): `{ $at }` is not a date and time
composition-kind-order = part { $index } ({ $kind }): `{ $at }` must come after the start
composition-kind-colour = part { $index } ({ $kind }): `{ $at }` is not a colour
composition-kind-plays-itself = part { $index } ({ $kind }): only a video of this site may start by itself
composition-kind-corner = part { $index } ({ $kind }): only a video of this site that plays on the page itself can go on in a corner
composition-kind-ring = part { $index } ({ $kind }): titles on a ring are not at the side too, and do not fold
composition-kind-settings-large = part { $index } ({ $kind }): `{ $at }` is larger than { NUMBER($max, useGrouping: "false") } bytes

## The design.
composition-design-bad = `{ $at }` is not a valid part of a design (an unknown key, or a value of the wrong type)
composition-design-newer = has a design made by a newer version of Corlith, which this version cannot change or replace
composition-design-no-part = the design has an entry `{ $id }` for a part that is not there
composition-design-area = { composition-design-where }: `{ $at }` names an area this kind of part does not have
composition-design-property = { composition-design-where }: `{ $at }` sets a property that does not exist
composition-design-not-taken = { composition-design-where }: `{ $at }` cannot be set on this area
composition-design-state = { composition-design-where }: `{ $at }` cannot differ by state
composition-design-focus = { composition-design-where }: `{ $at }` could hide the mark of keyboard focus
composition-design-value = { composition-design-where }: `{ $at }` does not have a value this property takes
composition-design-moving-place = { composition-design-where }: `{ $at }` has a film or a slideshow, which can only be behind a whole box, group or row of columns, the same on every screen
composition-design-moving-one = { composition-design-where }: `{ $at }` has more than one film or slideshow
composition-design-device = { composition-design-where }: `{ $at }` is not for a valid device
composition-design-devices = { composition-design-where }: `{ $at }` differs on more than { $max } devices
composition-design-values-part = { composition-design-where }: sets more than { $max } values
composition-design-values-page = the design sets more than { NUMBER($max, useGrouping: "false") } values
composition-design-sheet = the design makes a style sheet larger than { $max } KiB
composition-design-anchor = part { $index } ({ $kind }): has an anchor name that is not a lower-case letter followed by lower-case letters, digits, `-` or `_` (at most { $max } characters)
composition-design-anchor-reserved = part { $index } ({ $kind }): has an anchor name that is reserved
composition-design-anchor-twice = part { $index } ({ $kind }): has the same anchor name as another part
composition-design-condition-empty = part { $index } ({ $kind }): has conditions that say nothing

## Conversion.
composition-convert-has-design = has a design already
composition-convert-no-design = has no design
composition-convert-follows = follows the design of the original, which is switched there
composition-convert-not-empty = has a design or parts that would be lost
composition-convert-original-needed = follows the design of the original, which could not be read

## What "Simplify" loses.
composition-simplify-condition = part { $index } ({ $kind }): has conditions; remove the part or its conditions first
composition-simplify-page = the page's own look and frame are lost
composition-simplify-follow = the page no longer follows the design of the original
composition-simplify-look = part { $index } ({ $kind }): loses its look
composition-simplify-anchor = part { $index } ({ $kind }): loses its anchor name; links to it lead nowhere
composition-simplify-hide = part { $index } ({ $kind }): is shown on every device
composition-simplify-motion = part { $index } ({ $kind }): no longer moves
composition-simplify-names = part { $index } ({ $kind }): loses its name, label or element
composition-simplify-removed = part { $index } ({ $kind }): is removed
composition-simplify-contents = part { $index } ({ $kind }): is replaced by what is in it
composition-simplify-headings = part { $index } ({ $kind }): becomes headings, each followed by what was under it
composition-simplify-paragraph = part { $index } ({ $kind }): becomes a paragraph
composition-simplify-words = part { $index } ({ $kind }): shows all its words at once
composition-simplify-file = part { $index } ({ $kind }): becomes a link to its file
composition-simplify-date = part { $index } ({ $kind }): becomes its date
composition-simplify-afterwards = part { $index } ({ $kind }): loses what it shows after its date
composition-simplify-table = part { $index } ({ $kind }): becomes a table
composition-simplify-pictures = part { $index } ({ $kind }): becomes single images
composition-simplify-list = part { $index } ({ $kind }): becomes a list
composition-simplify-large = part { $index } ({ $kind }): no longer opens in a large view
composition-simplify-lost = part { $index } ({ $kind }): loses its `{ $at }`
composition-simplify-words-after = part { $index } ({ $kind }): its words become a paragraph after it
composition-simplify-name-before = part { $index } ({ $kind }): its file name becomes a paragraph before it
composition-simplify-marks = part { $index } ({ $kind }): loses underlined, struck, raised or lowered text
composition-simplify-colours = part { $index } ({ $kind }): loses the colours of its words
composition-simplify-text-links = part { $index } ({ $kind }): loses telephone links or links within the page
composition-simplify-link-words = part { $index } ({ $kind }): its link becomes a link on its words
composition-simplify-link-after = part { $index } ({ $kind }): its link becomes a part of its own after it
composition-simplify-link-lost = part { $index } ({ $kind }): loses its link
composition-simplify-flat = part { $index } ({ $kind }): is nested deeper than { $max } levels and is replaced by what is in it

## Changing content only.
composition-content-design = changes the design, which needs the permission to design pages
composition-content-design-part = part { $index } ({ $kind }): changes the design, which needs the permission to design pages
composition-content-structure = part { $index } ({ $kind }): is added, removed or moved, which needs the permission to design pages
composition-content-setting = part { $index } ({ $kind }): changes more than its content, which needs the permission to design pages
