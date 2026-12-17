### Problems found in entity fields, subtypes and translations, shown next to the form field.

entity-required = is required
entity-too-long = must be at most { NUMBER($max, useGrouping: "false") } characters
entity-must-be-list = must be a list of values
entity-must-not-be-empty = must not be empty
entity-allows-at-most = allows at most { $count } values
entity-item-problem = item { $number }: { $problem }
entity-field-shared = is shared by every language: it is changed on the original, never on a translation
entity-unknown-field = is not a field of this subtype
entity-field-type-unavailable = field type `{ $field_type }` is not available
entity-language-invalid = must be a language code such as `en` or `pt-br`
entity-changed-twice = an entity is changed twice
entity-pending-base-moved = the published version changed after this version was written: save this version again to base it on the published one, then move it (entity { $id })
entity-referenced-by-pending = entity { $target } is referenced by the version of entity { $source } waiting in review (field `{ $field }`); publish or change that version first
entity-hook-introduced-value = was changed by an extension's hook to a value that was neither submitted nor stored; such a field may only keep a submitted or stored value
entity-reference-must-exist = must reference an existing `{ $entity_type }` entity
entity-reference-must-exist-subtypes = must reference an existing `{ $entity_type }` entity of one of these subtypes: { $subtypes }
entity-unknown-subtype = unknown subtype `{ $entity_type }.{ $subtype }`
entity-unknown-field-type = unknown field type `{ $name }`
entity-unknown-entity-type = unknown entity type `{ $name }`
entity-unknown-target-type = unknown target entity type `{ $name }`
entity-closed-type = `{ $entity_type }` entities are written by their own module only.

### Translations.

entity-translation-original-fixed = a translation's original cannot change
entity-translation-original-missing = must name an existing original item of the same content type
entity-translation-language-fixed = a translation's language cannot change
entity-translation-language-of-original = is the language of the original
entity-translation-language-taken = the item already has a translation in this language
entity-translation-language-in-use = the item has a translation in this language; delete it first

### Subtype definitions.

entity-subtype-rename-same = the new name is the current name
entity-subtype-single = `{ $entity_type }` items have one subtype of their own; another cannot be created
entity-subtype-fixed = the subtype of `{ $entity_type }` items cannot be deleted or renamed
entity-subtype-field-reserved = `{ $name }` is a reserved name for this kind of item
entity-subtype-order-invalid = the new order must name every field exactly once
entity-subtype-field-duplicate = duplicate field name
entity-subtype-field-type-fixed = the type of an existing field cannot change; remove and re-add it
entity-subtype-malformed = is not a subtype: { $error }
entity-subtype-stored-name = a subtype named `{ $subtype }` must be stored as `{ $key }`
entity-subtype-has-entities = the subtype still has entities and cannot be deleted

### Field type checks.

entity-field-must-be-string = must be a string
entity-field-settings-invalid = invalid settings: { $error }
entity-field-range-order = min ({ $min }) must not exceed max ({ $max })
entity-field-at-least = must be at least { $min }
entity-field-at-most = must be at most { $max }
entity-field-max-length-min = max_length must be at least 1
entity-field-too-long = must be at most { NUMBER($max, useGrouping: "false") } characters
entity-field-must-be-integer = must be an integer
entity-field-must-be-number = must be a number
entity-field-must-be-boolean = must be true or false
entity-field-must-be-datetime = must be an RFC 3339 date and time
entity-field-must-be-email = must be a valid email address
entity-field-must-be-url = must be an absolute http(s) URL
entity-field-allowed-values-empty = allowed_values must not be empty
entity-field-allowed-value-twice = allowed value `{ $value }` is listed twice
entity-field-not-allowed = `{ $value }` is not an allowed value
entity-field-target-type-required = target_type is required
entity-field-target-type-closed = `{ $name }` entities cannot be referenced: only their own module reads and writes them
entity-field-must-be-entity-id = must be an entity id (UUID)
entity-field-format-twice = allowed format `{ $format }` is listed twice
entity-field-formatted-shape = must be an object with the text as `value` and a text format name as `format`
entity-field-format-not-offered = the text format `{ $format }` is not offered for this field
entity-config-kept = the document `{ $name }` is never deleted
