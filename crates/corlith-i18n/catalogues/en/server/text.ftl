### Problems found rendering formatted text, and in a text format's configuration.

text-input-too-large = the text is { NUMBER($size, useGrouping: "false") } bytes long; at most { NUMBER($limit, useGrouping: "false") } are accepted
text-output-too-large = the rendered text would be larger than { NUMBER($limit, useGrouping: "false") } bytes
text-too-deep = the markup nests more than { NUMBER($limit, useGrouping: "false") } elements deep
text-too-many-elements = the markup has more than { NUMBER($limit, useGrouping: "false") } elements
text-unstable = the markup could not be brought to a stable form
text-unknown-filter = unknown text filter `{ $name }`
text-filter-failed = text filter `{ $filter }` failed: { $message }
text-invalid-format = invalid text format: { $detail }
text-format-label = invalid text format: label must be 1 to 128 characters
text-format-version = invalid text format: version must be at least 1
text-format-filters-count = invalid text format: at most { $max } filters
text-format-heading-ids = invalid text format: the heading_ids filter needs policy.heading_ids
text-limits-range = invalid text format: limits.{ $name } must be between 1 and { NUMBER($ceiling, useGrouping: "false") }
text-limits-output = invalid text format: limits.max_output_bytes must be at least limits.max_input_bytes
text-filter-registered = invalid text format: a filter named `{ $name }` is already registered
text-policy-element = invalid text format: element `{ $element }` cannot be allowed
text-policy-attribute-on = invalid text format: attribute `{ $attr }` cannot be allowed on `{ $element }`
text-policy-attribute-global = invalid text format: attribute `{ $attr }` cannot be allowed globally
text-policy-scheme = invalid text format: URL scheme `{ $scheme }` cannot be allowed
text-policy-classes-element = invalid text format: classes are listed for `{ $element }`, which is not allowed
text-policy-class-name = invalid text format: `{ $class }` is not an acceptable class name
text-policy-id-prefix = invalid text format: id_prefix must be a lower-case letter, up to 15 letters or digits, then `-`
text-policy-image-dimension = invalid text format: images.max_dimension must be between 1 and { NUMBER($max, useGrouping: "false") }
text-policy-image-host = invalid text format: images.hosts: `{ $host }` is not a host name (lower case, optionally with :port)
text-policy-implied = invalid text format: allowing `{ $element }` needs `{ $need }` too
