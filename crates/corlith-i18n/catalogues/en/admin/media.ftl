### The media library and file uploads.

admin-media-title = Media
admin-media-all = Every uploaded file.
admin-media-own = The files you uploaded.
admin-media-no-upload = You may not upload files; you can view the library.
admin-media-library = Media library
admin-media-empty = No files have been uploaded yet.
admin-media-name = Name
admin-media-size = Size
admin-media-visibility = Visibility
admin-media-public = public
admin-media-private = private
admin-media-used = Used
admin-media-used-times = { NUMBER($count, useGrouping: "false") } { $count ->
    [one] time
   *[other] times
 }
admin-media-uploaded-at = Uploaded

## The upload form.
admin-media-upload-form = Upload a file
admin-media-file = File
admin-media-up-to = Up to { $size }.
admin-media-visibility-public = Public: anyone with the link
admin-media-visibility-private = Private: only people who may see the content that uses it
admin-media-progress = Upload progress
admin-media-upload = Upload
admin-media-choose-file = Choose a file to upload.
admin-media-uploading = Uploading { $name }.
admin-media-uploaded = Uploaded { $name }.
admin-media-kind-refused = Files of this kind are not accepted. Accepted: { $list }.
admin-media-upload-failed = The upload failed.
admin-media-upload-unsent = The upload could not be sent. Check your connection and try again.

## One file.
admin-media-back = Back to the media library
admin-media-delete-aria = Delete { $name }
admin-media-delete-title = Delete “{ $name }”?
admin-media-delete-message = The file is deleted permanently.
admin-media-in-use = This file cannot be deleted while content uses it. Remove it from the items listed below first.
admin-media-preview-alt = Preview of { $name }
admin-media-dimensions = Dimensions
admin-media-dimensions-value = { NUMBER($width, useGrouping: "false") } × { NUMBER($height, useGrouping: "false") } pixels
admin-media-temporary = Temporary: not used by any content yet
admin-media-permanent = Permanent
admin-media-sha = SHA-256
admin-media-usage = Where it is used
admin-media-usage-more = { $count ->
    [one] …and one more place.
   *[other] …and { NUMBER($count, useGrouping: "false") } more places.
 }
admin-media-unused = Nothing uses this file.
admin-media-field-use = (field { $field })
admin-media-text-use = (its text names the file)
admin-media-cited-use = (its text names the file; written by someone who could not attach it, so it does not stop deleting it)
admin-media-revision-use = (one of its revisions names the file; it does not stop deleting it)
admin-media-working-copy-use = (an unsaved working copy names the file; it does not stop deleting it)
admin-media-new-working-copy-use = Your unsaved working copy of a new item (it does not stop deleting the file)
admin-media-configuration-use = The site's configuration
admin-media-configuration-named-use = The site's configuration: { $name }
admin-media-key-value-use = Data a module or plugin stored
admin-media-redirect-use = A redirect
admin-media-redirect-named-use = A redirect from { $name }
admin-media-hidden-live-use = Something you may not see uses the file
admin-media-hidden-kept-use = Something you may not see names the file (it does not stop deleting it)
admin-media-purge = Erase
admin-media-purge-aria = Erase { $name } whatever names it
admin-media-purge-title = Erase “{ $name }”?
admin-media-purge-message = The file and its renditions are removed from storage, even while something names it. { $count ->
    [0] Nothing names it now.
    [one] The place listed below will show a missing image or a link that leads nowhere where it was.
   *[other] The { NUMBER($count, useGrouping: "false") } places listed below will show a missing image or a link that leads nowhere where it was.
 } Copies a browser or another cache already holds may be shown for up to { NUMBER($minutes, useGrouping: "false") } { $minutes ->
    [one] minute
   *[other] minutes
 } more; backups are not reached. You may be asked for your password first.
admin-media-purged = Erased { $name }: its stored copies are gone. A last pass in { NUMBER($hours, useGrouping: "false") } { $hours ->
    [one] hour
   *[other] hours
 } removes anything a write still running leaves, and the erasure is then recorded complete. Copies cached elsewhere may be shown for up to { NUMBER($minutes, useGrouping: "false") } { $minutes ->
    [one] minute
   *[other] minutes
 } more.
admin-media-purge-requested = Erasure of { $name } requested: { $count ->
    [one] one stored copy is
   *[other] { NUMBER($count, useGrouping: "false") } stored copies are
 } not removed yet and will be retried until storage confirms it. Copies cached elsewhere may be shown for up to { NUMBER($minutes, useGrouping: "false") } { $minutes ->
    [one] minute
   *[other] minutes
 } more.
admin-media-delete-unseen = { $count ->
    [one] One place you may not see names this file; it will be left without it.
   *[other] { NUMBER($count, useGrouping: "false") } places you may not see name this file; they will be left without it.
 }
admin-media-same-content = Identical files
admin-media-same-content-description = These files you may manage have exactly the same content. Erasing this one leaves them: erase each one from its own page.
admin-media-renditions-title = Visitors load every picture in full size
admin-media-renditions = This site makes no smaller copies of its pictures, so pages load slowly on a phone. Whoever runs the site can add the lines below to its settings file and start it again. Pictures that are here already get their smaller copies when somebody first looks at them.

## Films of outside services

admin-media-films = Films of outside services
admin-media-films-description = Plugins may show films of these services. Allowed, a film plays on the page once a visitor presses play; the page says beforehand which service is contacted. Not allowed, it stays a link.
admin-media-films-host = Contacts { $host } after the press. The service learns the visitor’s address and that the film is on your site.
