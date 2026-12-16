### Problems found in a catalogue: a package's, or an override typed in the admin.

catalogue-too-large = The catalogue is larger than { $limit } bytes.
catalogue-too-deep = The catalogue nests placeables or calls more than { $limit } deep.
catalogue-syntax = The catalogue is not valid Fluent (line { $line }).
catalogue-unknown-scope = “{ $scope }” is not a catalogue scope.
catalogue-id-prefix = The message “{ $id }” must start with “{ $prefix }”.
catalogue-id-reserved = The message “{ $id }” uses an id reserved for packages.
catalogue-duplicate = The message “{ $id }” is defined more than once.
catalogue-forbidden-character = The message “{ $id }” holds a character that is not allowed ({ $code }).
catalogue-markup = The message “{ $id }” holds markup; messages are plain text.
catalogue-single-line = The message “{ $id }” is a single line (a mail subject): it cannot break lines.
catalogue-unknown-function = The message “{ $id }” calls an unknown function, { $function }.
catalogue-unknown-option = The message “{ $id }” passes an option that is not allowed, { $option }.
catalogue-option-value = The message “{ $id }” gives the option { $option } a value it does not take.
catalogue-pattern-too-long = The message “{ $id }” is longer than { $limit } characters.
catalogue-too-many-placeables = The message “{ $id }” has more than { $limit } placeables.
catalogue-too-many-entries = The catalogue has more than { $limit } messages.
catalogue-unknown-reference = The message “{ $id }” refers to “{ $target }”, which it cannot use.
catalogue-cycle = The message “{ $id }” refers to itself through other messages.
catalogue-expands-too-far = The message “{ $id }” expands to more than { $limit } characters.
catalogue-references-too-deep = The message “{ $id }” refers through more than { $limit } levels of messages.
catalogue-override-unknown = There is no message “{ $id }” to override.
catalogue-override-length = An override is 1 to { $limit } characters long.
catalogue-override-variable = The override of “{ $id }” uses { $variable }, which the message does not have.
catalogue-override-reference = The override of “{ $id }” may not refer to other messages.
catalogue-override-shape = The override of “{ $id }” must be the text of that one message.
