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
admin-media-unused = Nothing uses this file.
admin-media-hidden-use = An item you may not view ({ $type }, field { $field })
admin-media-field-use = (field { $field })
