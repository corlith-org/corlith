### Text the media module shows to people: uploads, images and file fields.

### Problems with a file field and its settings.

media-field-settings-invalid = invalid settings: { $error }
media-field-text-too-long = { $key } must be at most { NUMBER($max, useGrouping: "false") } characters
media-field-text-control = { $key } must not contain control characters
media-field-text-not-string = { $key } must be a string
media-field-type-not-allowed = `{ $mime }` cannot be allowed in a { $field } field
media-field-max-size-min = max_size must be at least 1
media-field-image-only = max_width, max_height and alt_required apply to image fields only
media-field-dimensions-min = max_width and max_height must be at least 1
media-field-must-be-object = must be an object with a file_id
media-field-file-id = file_id must be a file id
media-field-unknown-property = `{ $property }` is not a property of a { $field } value
media-field-alt-required = alt text is required

### Problems with a file that a field points at.

media-reference-missing = references a file that does not exist
media-reference-not-yours = references a file that belongs to someone else
media-reference-type = does not accept files of type { $mime }
media-reference-size = accepts files of at most { NUMBER($max, useGrouping: "false") } bytes
media-reference-dimensions = the image is larger than this field allows

### Problems with an upload.

media-upload-extension-missing = must have a file name extension
media-upload-empty = is empty
media-upload-type-unknown = is of a type that is not accepted
media-upload-type-not-allowed = files of the type { $mime } are not allowed on this site (setting media.upload.allowed_types)
media-upload-type-mismatch = is { $mime }, but was sent as { $declared }
media-upload-extension-mismatch = has the extension .{ $extension }, which does not match its type { $mime }
media-upload-svg-too-large = is too large for an SVG image
media-upload-too-large-pixels = is { NUMBER($width, useGrouping: "false") }×{ NUMBER($height, useGrouping: "false") } pixels; the largest allowed is { $max_width }×{ $max_height }
media-upload-any-size = any
media-upload-too-slow = upload was too slow and was stopped; try again
media-upload-interrupted = upload was interrupted
media-upload-too-large = is larger than this site takes: at most { $limit }
media-too-slow = took too long to process

### Files that are never accepted.

media-never-script = is a script, which is never accepted
media-never-markup = is HTML, XML or script markup, which is never accepted
media-never-windows-executable = is a Windows executable, which is never accepted
media-never-elf-executable = is an ELF executable, which is never accepted
media-never-macho-executable = is a Mach-O executable or Java class, which is never accepted
media-never-webassembly = is a WebAssembly module, which is never accepted
media-never-legacy-office = is a legacy Office document (may carry macros), which is never accepted
media-never-other = is { $what }, which is never accepted

### SVG images that are refused.

media-svg-cdata = is an SVG image that contains a CDATA section
media-svg-css-escape = is an SVG image that contains a CSS escape
media-svg-processing-instruction = is an SVG image that contains a processing instruction
media-svg-script-url = is an SVG image that contains a script or data URL
media-svg-element = is an SVG image that contains an element that is not allowed in an SVG image
media-svg-event-handler = is an SVG image that contains an event handler
media-svg-character-reference = is an SVG image that contains an invalid character reference
media-svg-document-type = is an SVG image that declares a document type
media-svg-namespace = is an SVG image that declares a namespace that is not allowed in an SVG image
media-svg-encoding = is an SVG image that declares an encoding other than UTF-8
media-svg-attribute = is an SVG image that has an attribute that is not allowed in an SVG image
media-svg-root-elements = is an SVG image that has more than one root element
media-svg-text-outside-root = is an SVG image that has text outside the root element
media-svg-too-many-elements = is an SVG image that has too many elements
media-svg-style-import = is an SVG image that imports a style sheet
media-svg-xml-version = is an SVG image that is not XML 1.0
media-svg-not-svg = is an SVG image that is not an SVG document
media-svg-not-well-formed = is an SVG image that is not well-formed XML
media-svg-too-deep = is an SVG image that nests elements too deeply
media-svg-external-resource = is an SVG image that references an external resource
media-svg-entity = is an SVG image that uses an entity other than the XML built-ins
media-svg-control-characters = is an SVG image that contains control characters
media-svg-not-utf8 = is an SVG image that is not valid UTF-8
media-svg-too-large = is an SVG image that is too large for an SVG image
media-svg-other = is an SVG image that { $problem }

### Problems with an image.

media-image-limits = exceeds the image size limits
media-image-corrupt = is not a valid image: it ends early or is corrupt
media-image-invalid = is not a valid image: { $error }
media-image-no-pixels = has no pixels
media-image-too-large-pixels = is { NUMBER($width, useGrouping: "false") }×{ NUMBER($height, useGrouping: "false") } pixels; the limit is { NUMBER($max_width, useGrouping: "false") }×{ NUMBER($max_height, useGrouping: "false") }
media-image-too-many-pixels = has { NUMBER($pixels, useGrouping: "false") } pixels; the limit is { NUMBER($max, useGrouping: "false") }
media-image-frame-headers = has more than one frame header
media-image-too-many-scans = has too many scans (at most { NUMBER($max, useGrouping: "false") })
media-image-animated = is animated, which is not accepted here
media-image-too-many-frames = has too many frames (at most { NUMBER($frames, useGrouping: "false") } frames and { NUMBER($pixels, useGrouping: "false") } pixels in total)
media-image-too-much-memory = would need about { NUMBER($needed, useGrouping: "false") } MiB to process; the limit is { NUMBER($max, useGrouping: "false") } MiB

### Other problems with files.

media-scan-refused = was refused by the content scanner: { $reason }
media-quota-files-site = the site's file quota is used up
media-quota-files-user = your file quota is used up
media-quota-bytes-site = the site's storage quota does not have room for this file
media-quota-bytes-user = your storage quota does not have room for this file
media-rendition-device-name = is a device name on Windows; choose another
media-rendition-operations = a rendition has 1 to { NUMBER($max, useGrouping: "false") } operations
media-rendition-quality = must be between 1 and 100
media-rendition-sides = sides must be between 1 and { NUMBER($max, useGrouping: "false") } pixels
media-signing-nul = must not contain NUL
media-signing-lifetime = a signed link may last at most { NUMBER($seconds, useGrouping: "false") } seconds
media-key-invalid = not a valid storage key
