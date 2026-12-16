### The plugin assistant: describe a plugin, get a draft to review.

admin-assistant-title = Plugin assistant
admin-assistant-description = Describe a plugin and get a draft to review. Drafts are never installed automatically.
admin-assistant-not-configured-title = The assistant is not configured
admin-assistant-not-configured-body = An AI provider has not been set up in the server settings, so drafts cannot be generated.
admin-assistant-request-legend = Plugin request
admin-assistant-plugin-id = Plugin id
admin-assistant-plugin-id-help = Machine name for the new plugin.
admin-assistant-instructions = What should the plugin do?
admin-assistant-generating-button = Generating…
admin-assistant-generate = Generate draft
admin-assistant-failed-title = The draft could not be generated
admin-assistant-cancelled-title = Generation cancelled
admin-assistant-cancelled-body = Nothing was generated. Change the request and try again.
admin-assistant-connection-ended = The connection ended before the draft was finished. Try again.
admin-assistant-connection-failed = The connection to the server failed. Check your connection and try again.

## Progress.
admin-assistant-progress = Generating
admin-assistant-output = Model output
admin-assistant-sending = Sending the request…
admin-assistant-working = The model is working on the draft…
admin-assistant-revising = The model is revising the draft (round { NUMBER($round, useGrouping: "false") })…
admin-assistant-submitting = The model is submitting the draft for checking…
admin-assistant-rejected = The draft of round { NUMBER($round, useGrouping: "false") } had { $problems ->
    [one] { NUMBER($problems, useGrouping: "false") } problem
   *[other] { NUMBER($problems, useGrouping: "false") } problems
}; the model is fixing them…

## The draft.
admin-assistant-draft = Draft plugin
admin-assistant-warnings = Check before using this draft
admin-assistant-requested = Requested capabilities
admin-assistant-none = None.
admin-assistant-changes = Capability changes from the original
admin-assistant-kept = Kept
admin-assistant-removed = Removed
admin-assistant-added = Added
admin-assistant-dependencies = Dependencies
admin-assistant-sdk-only = Only the plugin SDK.
admin-assistant-features = (features: { $list })
admin-assistant-files = Files
admin-assistant-no-files = The draft contains no files.
