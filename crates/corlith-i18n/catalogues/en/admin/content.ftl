### Content: the list, the form, revisions, translations, schedules, references and the preview.

## The list.
admin-content-add = Add { $type }
admin-content-filter = Filter content
admin-content-search-titles = Search titles
admin-content-search-text = Search text
admin-content-search-text-description = Words found in the title or the searched fields, most relevant first.
admin-content-all-types = All types
admin-content-any-status = Any status
admin-content-stage = Stage
admin-content-any-stage = Any stage
admin-content-reset = Reset
admin-content-items-caption = { $type } items
admin-content-empty-filtered = No content matches these filters.
admin-content-empty = No content yet.
admin-content-author = Author
admin-content-updated = Updated
admin-content-revisions-of = Revisions of { $title }
admin-content-delete-aria = Delete { $title }
admin-content-delete-title = Delete “{ $title }”?
admin-content-delete-message = The item and all of its revisions will be permanently deleted.

## The form.
admin-content-translate-heading = Translate “{ $title }” into { $language }
admin-content-edit-translation-heading = Edit the { $language } translation of “{ $title }”
admin-content-edit-heading = Edit { $title }
admin-content-create-heading = Create { $type }
admin-content-translating-title = Translating into { $language }
admin-content-translating-body = Only the fields that differ per language are translated here. Shared fields are changed on the original, and every language shows them.
admin-content-outdated-title = The original changed since this translation was saved
admin-content-outdated-body = Check the translation against the original. Saving marks it as current unless you keep it marked.
admin-content-entry-form = Entry form
admin-content-entry-form-description = Changing it reloads the form: save your changes first.
admin-content-unsaved-title = You have unsaved changes
admin-content-copy-before = Your changes from
admin-content-copy-after = were kept as a draft that only you can see.
admin-content-copy-conflict = Someone saved this item after you made those changes. Restoring them and saving replaces the newer version's values with yours.
admin-content-restore-over = Restore my changes over the newer version
admin-content-restore = Restore my changes
admin-content-discard = Discard them
admin-content-changed-title = This item was changed by someone else
admin-content-changed-body = Your draft is kept, but saving will be refused until you reload the latest version.
admin-content-stale-title = This content was changed by someone else
admin-content-stale-body = Your changes have not been saved. Copy anything you need, then reload to edit the latest version.
admin-content-reload = Reload latest version
admin-content-keep-outdated = Keep it marked as outdated
admin-content-key = Key
admin-content-key-help = Optional. Menus, zones and files moved to another site name the item by it. Lower-case letters, digits and “_”, starting with a letter. It stays with this item for good.
admin-content-key-fixed = Menus, zones and files moved to another site name the item by it. It cannot be changed here.
admin-content-draft-saving = Saving draft…
admin-content-draft-saved = Draft saved
admin-content-draft-failed = Your changes could not be saved as a draft; they are still in this page.

## Revisions.
admin-content-revisions-title = Revisions of { $title }
admin-content-revisions-caption = Revisions, newest first
admin-content-revisions-empty = No revisions.
admin-content-saved = Saved
admin-content-pending-version = Pending version
admin-content-log-message = Log message
admin-content-made-by = Made by
admin-content-by-unrecorded = Not recorded (an earlier version)
admin-content-by-operator = The command line's operator
admin-content-by-account = An account
admin-content-by-agent = An agent, for its owner
admin-content-by-agent-named = The agent { $agent }, for its owner
admin-content-by-unattended = An account, with no one present
admin-content-by-system = The system
admin-content-by-plugin = A plugin
admin-content-by-visitor = A visitor
admin-content-by-self-service = A self-service link
admin-content-by-front = through { $front }
admin-content-by-tool = with the tool { $tool }
admin-content-by-token = with the API token { $token }
admin-content-current = Current
admin-content-revert = Revert
admin-content-revert-aria = Revert to the revision saved { $date }
admin-content-revert-title = Revert to this revision?
admin-content-revert-message = A new revision will be created with the content of this one. Later revisions are kept.

## Scheduled changes.
admin-content-scheduled-title = Scheduled
admin-content-scheduled-description = Changes waiting for their time, shown in the site's time zone ({ $zone }).
admin-content-scheduled-empty = Nothing is scheduled.
admin-content-scheduled-caption = Scheduled changes
admin-content-scheduled-when = When ({ $zone })
admin-content-item = Item
admin-content-scheduled-change = Change
admin-content-scheduled-by = Scheduled by
admin-content-action-publish = Publish
admin-content-action-unpublish = Unpublish
admin-content-zone = Site time zone
admin-content-zone-description = Every page shows times on this clock, to everybody, and times are entered on it. Choose a name such as Europe/Berlin or America/New_York. Changes already planned keep their moment; what plugins do daily or weekly follows the new clock.
admin-content-zone-none = None is chosen yet: times are shown in each reader's own.
admin-content-zone-change = Change the site's time zone
admin-content-zone-save = Save time zone
admin-content-share = Share a preview
admin-content-share-title = Links to a preview of { $title }
admin-content-share-description = A link shows the newest saved version of this item to anybody who has it, without an account, until the link ends, somebody withdraws it, or the version is published. It follows later saves. It also shows an item that visitors may not see even once it is published.
admin-content-share-back = Back to editing
admin-content-share-public = Everybody can see the newest version of this item. There is no preview to share.
admin-content-share-make = Make a link
admin-content-share-days = Days it works
admin-content-share-days-description = From 1 to { $max }.
admin-content-share-made = The link is made
admin-content-share-once = Copy it now: it is not shown again. Whoever has it sees the item.
admin-content-share-address = Address of the link
admin-content-share-copy = Copy the link
admin-content-share-copied = Copied
admin-content-share-copy-failed = It could not be copied. Select the address and copy it.
admin-content-share-links = Links that work now
admin-content-share-none = No link shares a preview of this item.
admin-content-share-by = Made by
admin-content-share-by-token = { $name }, with an API token
admin-content-share-made-at = Made
admin-content-share-until = Works until
admin-content-share-opened = First opened
admin-content-share-not-opened = Not yet
admin-content-share-withdraw = Withdraw
admin-content-share-withdraw-label = Withdraw the link by { $name }, made { $made }
admin-content-share-withdraw-title = Withdraw this link?
admin-content-share-withdraw-message = Whoever has it sees nothing any more.
admin-content-share-withdraw-all = Withdraw all links
admin-content-share-withdraw-all-title = Withdraw all links to this item?
admin-content-share-withdraw-all-message = Whoever has one sees nothing any more.
admin-content-preview-max = Longest a link to a preview may last, in days
admin-content-preview-max-description = From 1 to { $max }. Links already made keep their end.
admin-content-preview-max-save = Save the longest time

## One item's schedule.
admin-content-schedule = Schedule
admin-content-schedule-zone = Time zone: { $zone }.
admin-content-schedule-help-before = Publishing and unpublishing happen at these times with your rights as they are then.
admin-content-schedule-help-after = Leave a time empty to cancel it. A scheduled publish publishes the item as it was when the schedule was saved: if someone else changes it, or it is unpublished, the publish is skipped until the schedule is saved again.
admin-content-schedule-stale = The item changed since this publish was scheduled. Save the schedule again to publish the current version.
admin-content-publish-at = Publish at
admin-content-unpublish-at = Unpublish at
admin-content-schedule-save = Save schedule

## Viewing an item.
admin-content-show-description = { $type }, shown as the presentation “{ $presentation }”.
admin-content-presentation = Presentation
admin-content-show-empty = This presentation shows nothing of this item to you.

## What references an item.
admin-content-references-title = What references { $title }
admin-content-back = Back to the list
admin-content-references-before = These items refer to
admin-content-references-after = While a reference refuses deletion, remove it from the item (or delete the item) first.
admin-content-references-caption = Referencing items
admin-content-references-none-visible = None that you can see.
admin-content-references-none = Nothing references it any more.
admin-content-field = Field
admin-content-references-hidden = { $count ->
    [one] 1 more item references it
   *[other] { NUMBER($count, useGrouping: "false") } more items reference it
 } that you do not have access to. Ask someone who can see { $count ->
    [one] it
   *[other] them
 }.

## Translations.
admin-content-translations-title = Translations of “{ $title }”
admin-content-edit-original = Edit the original
admin-content-languages = Languages
admin-content-languages-empty = No languages are configured.
admin-content-language = Language
admin-content-disabled = disabled
admin-content-version = Version
admin-content-original = original
admin-content-not-translated = Not translated
admin-content-outdated = outdated
admin-content-translated-from = Translated from
admin-content-delete-translation-aria = Delete the { $language } translation
admin-content-delete-translation-title = Delete the { $language } translation?
admin-content-delete-translation-message = The original and the other translations stay.

## URL alias, page metadata and menu link.
admin-content-alias-legend = URL alias
admin-content-alias-description = The address the page is reached at, besides /content/…. Old addresses keep working.
admin-content-alias-manual = Set the alias by hand
admin-content-alias = Alias
admin-content-alias-manual-help = Starts with /. Leave empty to remove the alias.
admin-content-alias-no-pattern = This content type has no alias pattern, so the item gets no generated alias.
admin-content-alias-generated = Generated from the pattern { $pattern }
admin-content-meta-legend = Page metadata
admin-content-meta-description = What search engines and link previews show. Leave empty to use the item's own title.
admin-content-meta-title = Page title
admin-content-meta-description-label = Description
admin-content-meta-noindex = Hide from search engines
admin-content-menu-legend = Add to menu
admin-content-menu-enabled = Show in a menu
admin-content-menu = Menu
admin-content-menu-parent = Parent link
admin-content-menu-top = Top level
admin-content-menu-text = Link text
admin-content-menu-text-description = Leave empty to use the item's title.

## The preview of a working copy.
admin-content-preview-title = Preview: { $title }
admin-content-preview-body = This is your unsaved draft of this { $type }: nobody else can see it.
admin-content-preview-back = Back to editing
admin-content-by = By { $owner }
