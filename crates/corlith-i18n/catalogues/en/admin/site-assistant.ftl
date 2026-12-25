### The site assistant: a wish in plain language, a plan to read, change and carry out.

admin-site-assistant-title = Site assistant
admin-site-assistant-description = Say what you want of your site in your own words. You get a plan to read and change. Nothing happens until you carry it out.
admin-site-assistant-off-title = The site assistant is off
admin-site-assistant-off-body = It needs a language model provider and the setting ai.site_assistant. Whoever runs the server can turn it on.
admin-site-assistant-message = What do you want of your site?
admin-site-assistant-message-more = What should be different, or what else do you want?
admin-site-assistant-message-help = For example: a content type for events with a date and a place, a listing of coming events, and a menu link to it. What you write is sent to the language model, so write no passwords and nothing private.
admin-site-assistant-send = Draft a plan
admin-site-assistant-thinking = The model is thinking.
admin-site-assistant-reading = The model is looking at the site ({ $tool }).
admin-site-assistant-drafted = The model has drafted a step ({ $tool }).
admin-site-assistant-drafted-refused = The site refused a drafted step ({ $tool }). The model may correct it.
admin-site-assistant-connection = The connection ended before the answer was there. Try again.
admin-site-assistant-failed-title = No answer
admin-site-assistant-busy-elsewhere = The model is still working on an answer for you, perhaps in another window.
admin-site-assistant-running = The plan is being carried out. Steps done: { $done } of { $count }.
admin-site-assistant-stopping = The plan stops after the step it is at. Steps done: { $done } of { $count }.
admin-site-assistant-plan-ready = { $count ->
    [one] The plan has one step. Read it below.
   *[other] The plan has { $count } steps. Read it below.
}
admin-site-assistant-no-plan = There is no plan. Read the answer above.
admin-site-assistant-said = Conversation
admin-site-assistant-you = You
admin-site-assistant-model = The language model
admin-site-assistant-model-note = What the language model writes may be wrong. Go by the steps of the plan: the site itself describes them.
admin-site-assistant-plan = Plan
admin-site-assistant-plan-body = This is what the site would do, in its own words. The steps run in this order.
admin-site-assistant-step-values = Values
admin-site-assistant-step-about = The item now
admin-site-assistant-step-found = The site checked it
admin-site-assistant-step-refused = Why it cannot be carried out
admin-site-assistant-step-result = Result
admin-site-assistant-step-failed = Why it failed
admin-site-assistant-check-ready = Checked
admin-site-assistant-check-again = Checked, and again at its turn
admin-site-assistant-check-again-body = An earlier step changes what this one works on. What you read here was checked before that, so the site checks the step once more when its turn comes.
admin-site-assistant-check-later = Checked later
admin-site-assistant-check-later-body = It needs what an earlier step makes, so the site checks it when its turn comes.
admin-site-assistant-check-refused = Cannot be carried out
admin-site-assistant-progress-running = Running
admin-site-assistant-progress-done = Done
admin-site-assistant-progress-failed = Failed
admin-site-assistant-progress-not-run = Not run
admin-site-assistant-progress-unknown = Not known
admin-site-assistant-remove = Remove
admin-site-assistant-remove-label = Remove step { $number }: { $step }
admin-site-assistant-refused-title = The plan cannot be carried out like this
admin-site-assistant-refused-body = Remove the steps that cannot be carried out, or say what should be different.
admin-site-assistant-run = Carry out the plan
admin-site-assistant-run-title = { $count ->
    [one] Carry out one step?
   *[other] Carry out { $count } steps?
}
admin-site-assistant-run-message = The steps run one after the other, as you and with your permissions. The first one that fails stops the plan; what was done before it stays.
admin-site-assistant-stop = Stop after this step
admin-site-assistant-stop-other = Stop it
admin-site-assistant-clear = Start again
admin-site-assistant-clear-title = Delete this conversation?
admin-site-assistant-clear-message = What was said and the plan are deleted. What was carried out stays.
admin-site-assistant-full = This conversation has reached its length. Start again to go on.
admin-site-assistant-expires = Only you see this conversation. It is deleted:
admin-site-assistant-ended-done = The plan was carried out
admin-site-assistant-ended-done-body = Steps done: { $done } of { $count }. The audit log lists each, and some can be undone there.
admin-site-assistant-ended-failed = The plan stopped at a step that failed
admin-site-assistant-ended-failed-body = Steps done: { $done } of { $count }. They stay done; the steps after the failed one were not run.
admin-site-assistant-ended-stopped = You stopped the plan
admin-site-assistant-ended-stopped-body = Steps done: { $done } of { $count }. The others were not run.
admin-site-assistant-ended-unknown = The server stopped while the plan ran
admin-site-assistant-ended-unknown-body = Steps known to be done: { $done } of { $count }. Look at the site to see whether the step it was at was done. Nothing is run again.
admin-site-assistant-withheld-title = What the language model is not told
admin-site-assistant-withheld-configuration = How your site is built: its content types, menus and listings. Name them yourself where it matters.
admin-site-assistant-withheld-published = Your published content.
admin-site-assistant-withheld-unpublished = Drafts and other unpublished content.
