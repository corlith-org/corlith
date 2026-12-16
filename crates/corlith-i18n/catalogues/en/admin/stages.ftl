### Review stages: the stage sets, their form, the review queue and an item's stage.

## The list of stage sets.
admin-stages-title = Review stages
admin-stages-description = Stage sets: the stages items of a content type pass through before they are published, and the moves between them. Items in a live stage are published.
admin-stages-add = New stage set
admin-stages-full = A site has at most { $max } stage sets.
admin-stages-empty = There are no stage sets yet: content is published with its Published checkbox.
admin-stages-queue = Awaiting review
admin-stages-live = Live
admin-stages-move-count = { $count ->
    [one] 1 move
   *[other] { NUMBER($count, useGrouping: "false") } moves
 }
admin-stages-sets = Stage sets
admin-stages-set = Stage set
admin-stages-delete-aria = Delete the stage set { $label }
admin-stages-delete-title = Delete the stage set { $label }?
admin-stages-delete-message = Its content types are then published with their Published checkbox again. Items keep whether they are published now.

## The form.
admin-stages-new-title = New stage set
admin-stages-edit-title = Stage set: { $label }
admin-stages-form-description = The stages items pass through and the moves between them. Items in a live stage are published; a newer version of a published item waits as a pending version while the published one stays public.
admin-stages-back = All stage sets
admin-stages-basics = The stage set
admin-stages-label = Name shown
admin-stages-name = Machine name
admin-stages-name-help = Lower case letters, digits and underscores. It cannot be changed later.
admin-stages-about = Description (for site builders)
admin-stages-stages = Stages
admin-stages-stages-help = In order. At least one live stage and one that is not. At most { $max } stages.
admin-stages-stage-n = Stage { $n }
admin-stages-live-stage = Live (items in this stage are published)
admin-stages-add-stage = Add a stage
admin-stages-start = Starting stage
admin-stages-start-help = Where new items and new versions of published items begin. It is not live.
admin-stages-moves = Moves
admin-stages-moves-help = Each move has its own permission. At most { $max } moves.
admin-stages-move-n = Move { $n }
admin-stages-from = From
admin-stages-to = To
admin-stages-not-by-author = Authors of the version may not make this move (the own-work rule)
admin-stages-note-required = Needs a note
admin-stages-add-move = Add a move
admin-stages-subtypes = Content types
admin-stages-subtypes-help = Items of these content types pass through the stages. A content type uses at most one stage set.
admin-stages-covered = Uses the stage set { $set }.
admin-stages-no-types = There are no content types yet.
admin-stages-schedule = Schedules
admin-stages-scheduled-publish = Move a publish schedule makes
admin-stages-scheduled-unpublish = Move an unpublish schedule makes
admin-stages-choose = Choose…
admin-stages-save = Save the stage set
admin-stages-default-draft = Draft
admin-stages-default-publish = Publish
admin-stages-default-unpublish = Unpublish

## The review queue.
admin-stages-queue-description = Items waiting for a move you may make. Open an item to review it and make the move.
admin-stages-queue-empty = Nothing is awaiting review.
admin-stages-pending-help = The published version stays public while this one waits.
admin-stages-queue-translation = Translation ({ $langcode })
admin-stages-review = Review
admin-stages-review-aria = Review { $title }
admin-stages-content-type = Content type

## An item's stage, moves and history.
admin-stages-own-work = you changed this version, so someone else must make this move
admin-stages-problems = Problems
admin-stages-review-stage = Review stage
admin-stages-begins-in = A new item begins in
admin-stages-stage-colon = Stage:
admin-stages-live-version = Live version:
admin-stages-editing-pending = You are editing a pending version
admin-stages-pending-before = The published version stays public while this newer version waits in the stage
admin-stages-pending-after = Saving changes the pending version; a move into a live stage publishes it.
admin-stages-move = Move
admin-stages-own-work-choose = A move you may not make is shown but cannot be chosen: { $reason }.
admin-stages-save-without-moving = Save without moving
admin-stages-move-blocked = { $move } ({ $reason })
admin-stages-note = Note
admin-stages-note-needed-kept = This move needs a note. It is kept in the item's history.
admin-stages-note-kept = Kept in the item's history.
admin-stages-live-move-title = { $label }: move the published version to { $to }?
admin-stages-live-move-live = The published version moves to another live stage.
admin-stages-live-move-down = The published version is taken down. A pending version stays as it is.
admin-stages-note-needed = This move needs a note.
admin-stages-note-missing = Write a note for this move.
admin-stages-published-version = The published version
admin-stages-live-moves-help = These moves act on the version visitors see now, without saving the form.
admin-stages-own-work-disabled = A move you may not make is shown disabled: { $reason }.
admin-stages-created-in = created in { $stage }
admin-stages-saved-in = saved in { $stage }
admin-stages-moved-to = moved to { $stage }
admin-stages-history = History
admin-stages-history-empty = No history yet.
admin-stages-someone = someone
admin-stages-current-version = Current version
