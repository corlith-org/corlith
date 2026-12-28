### Display: presentations and entry forms.

admin-display-moved = { $label } moved to position { $position } of { $count }.
admin-display-locked = { $label } is required and cannot be hidden.
admin-display-hidden-announce = { $label } hidden.
admin-display-hidden = Hidden
admin-display-show = Show { $label }
admin-display-shown = { $label } shown, at the end.
admin-display-no-sections = No sections: every field is shown on its own.
admin-display-section-name = Section { $name }
admin-display-remove-section = Remove section { $label }
admin-display-new-section = New section
admin-display-add-section = Add section

## Index of a subtype's documents.
admin-display-add-label = Add a presentation or entry form
admin-display-kind = Kind
admin-display-kind-presentation = Presentation (how items are shown)
admin-display-kind-entry-form = Entry form (how items are edited)
admin-display-name-shown = Name shown
admin-display-key = Key
admin-display-key-help = Lower case letters, digits and underscores; derived from the name when empty.
admin-display-presentations = Presentations
admin-display-entry-forms = Entry forms
admin-display-none-empty = None.
admin-display-name = Name
admin-display-state = State
admin-display-built-in-changed = Built in, changed
admin-display-built-in-default = Built in, default
admin-display-custom = Custom
admin-display-reset = Reset
admin-display-reset-aria = { $kind ->
    [presentation] Reset the presentation { $name }
   *[other] Reset the entry form { $name }
}
admin-display-delete-aria = { $kind ->
    [presentation] Delete the presentation { $name }
   *[other] Delete the entry form { $name }
}
admin-display-reset-title = { $kind ->
    [presentation] Reset the presentation { $name }?
   *[other] Reset the entry form { $name }?
}
admin-display-delete-title = { $kind ->
    [presentation] Delete the presentation { $name }?
   *[other] Delete the entry form { $name }?
}
admin-display-reset-message = It goes back to showing every field with its default.
admin-display-delete-message = It is deleted for good.
admin-display-title = Display of { $label }
admin-display-description = How items of this content type are shown and edited (up to { NUMBER($max, useGrouping: "false") } of each).
admin-display-fields = Fields
admin-display-add-one = Add one

## Entry form and presentation editors.
admin-display-all = All presentations and forms
admin-display-fields-offered = Fields offered
admin-display-byline = Show type, author and date
admin-display-byline-help = Under the title on the item's own page.
admin-display-fields-shown = Fields shown
admin-display-sections = Sections
admin-display-edited-with = Edited with
admin-display-shown-as = Shown as
admin-display-label = Label
admin-display-required-in-form = Required in this form
admin-display-required-by-field = The field itself is required.
admin-display-help-text = Help text
admin-display-help-text-help = Replaces the field's description in this form.
admin-display-section-label = Section
admin-display-none-option = - None -
admin-display-settings-of = Settings of { $field }
admin-display-settings-json-of = Settings of { $field } (JSON)
admin-display-original = The original
admin-display-entry-title = Entry form: { $label }
admin-display-entry-description = How { $label } items are edited. Key { $name }.
admin-display-entry-description-built-in = How { $label } items are edited unless another form is chosen. Key { $name }.
admin-display-presentation-title = Presentation: { $label }
admin-display-presentation-description = How { $label } items are shown. Key { $name }.
admin-display-presentation-description-full = How { $label } items are shown on their own page. Key { $name }.
admin-display-presentation-description-listings = How { $label } items are shown in listings. Key { $name }.
admin-display-label-top = Above the value
admin-display-label-beside = Beside the value
admin-display-label-screen-reader = For screen readers only
admin-display-label-none = Not shown
