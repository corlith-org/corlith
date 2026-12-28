### What the admin area tells people: flash messages, problems, menu labels, permissions.

admin-is-required = is required
admin-must-not-be-empty = must not be empty
admin-must-be-key = must be a key
admin-not-a-revision-id = is not a revision id
admin-not-a-list-of-subtypes = is not a list of subtypes
admin-not-a-list-of-ids = is not a list of ids
admin-account-registration-requested = If that address can be used, we have sent a message to it. Open the link in it to confirm the address and choose your username and password.
admin-account-reset-requested = If an account uses that address, we have sent a message to it with a link to choose a new password.
admin-account-registration-throttled = If that address can be used, we have sent a message to it. Open the link in it to confirm the address and choose your username and password. You have made many requests: wait about { $minutes ->
    [one] { $minutes } minute
   *[other] { $minutes } minutes
} before asking again.
admin-account-reset-throttled = If an account uses that address, we have sent a message to it with a link to choose a new password. You have made many requests: wait about { $minutes ->
    [one] { $minutes } minute
   *[other] { $minutes } minutes
} before asking again.
admin-account-verified = Your address is confirmed and your password is set. You can log in.
admin-account-password-reset = Your password was changed. Log in with the new password.
admin-account-mismatch = does not match the password
admin-address-change-requested = If that address can be used, we have sent a message to it. Your address changes when you open the link in it; until then the one you have stays in use.
admin-address-link-requested = We have sent a message to your address. Open the link in it to confirm the address.
admin-address-throttled = You have made many requests: wait about { $minutes ->
    [one] { $minutes } minute
   *[other] { $minutes } minutes
} before asking again.
admin-address-confirmed = Your address is confirmed.
admin-address-changed = Your address is changed and confirmed. You were signed out everywhere else, and your API tokens have ended.
admin-address-updates-on = We will email you product updates and security updates.
admin-address-updates-off = We will not email you product updates and security updates.
admin-login-failed = These credentials do not match our records.
admin-login-throttled-seconds = Too many attempts. Try again in { $count ->
    [one] { $count } second
   *[other] { $count } seconds
}.
admin-login-throttled-minutes = Too many attempts. Try again in { $count ->
    [one] { $count } minute
   *[other] { $count } minutes
}.
admin-wrong-password = This is not your current password.
admin-config-saved = Configuration saved.
admin-config-import-password-needed = Enter your current password to preview or apply the import.
admin-config-import-preview-needed = Preview the import before applying it.
admin-config-import-not-previewed = This is not the archive that was previewed. Preview it again.
admin-config-import-nothing = Nothing to import: the configuration already matches.
admin-config-imported = Configuration imported: { $created } created, { $updated } updated, { $deleted } deleted.
admin-token-password-needed = Enter your current password to make a token.
admin-token-revoked = Revoked the token { $name } ({ $prefix }).
admin-caches-cleared = Every cache was cleared.
admin-assistant-not-configured = The assistant is not configured (set ai.api_key).
admin-search-throttled = too many searches; try again in { $seconds } seconds
admin-content-stale = This content was changed by someone else after you opened it. Reload the page and apply your changes again.
admin-content-created = Created “{ $title }”.{ $has_address ->
    [1] { " " }Its address is { $address }.
   *[other] { "" }
}
admin-content-saved-notice = Saved “{ $title }”.{ $has_address ->
    [1] { " " }Its address is { $address }.
   *[other] { "" }
}{ $has_notice ->
    [1] { " " }{ $notice }
   *[other] { "" }
}
admin-translation-added = Added the translation “{ $title }”.{ $has_address ->
    [1] { " " }Its address is { $address }.
   *[other] { "" }
}
admin-content-referenced = “{ $title }” was not deleted: something references it.
admin-content-deleted = Deleted “{ $title }”.
admin-content-reverted = Reverted “{ $title }” to an earlier revision.
admin-menu-dashboard = Dashboard
admin-menu-content = Content
admin-menu-structure = Structure
admin-menu-people = People
admin-menu-roles = Roles
admin-menu-cards = Account cards
admin-menu-own-card = Your card
admin-cards-saved = Saved the card of { $name }.
admin-cards-translation-removed = Removed the translation of the card.
admin-cards-settings-saved = Saved the card settings.
admin-menu-permissions = Permissions
admin-menu-browse-plugins = Browse plugins
admin-menu-plugins = Plugins
admin-menu-group-content = Content
admin-menu-group-structure = Structure
admin-menu-group-appearance = Appearance
admin-menu-group-people = People
admin-menu-group-languages = Languages
admin-menu-group-system = System
admin-menu-group-own = Your account
admin-menu-plugin-pages = From your plugins
admin-menu-assistant = Assistant
admin-menu-config = Configuration
admin-menu-audit = Audit log
admin-menu-events = Events
admin-menu-imports = Imports
admin-menu-jobs = Jobs
admin-menu-mail = Mail
admin-menu-caches = Caches
admin-menu-text-formats = Text formats
admin-menu-media = Media
admin-menu-paths = URL aliases
admin-menu-redirects = Redirects
admin-menu-menus = Menus
admin-menu-scheduled = Scheduled
admin-menu-review = Awaiting review
admin-menu-stages = Review stages
admin-menu-terms = Terms
admin-menu-themes = Themes
admin-menu-placements = Pieces
admin-menu-listings = Listings
admin-menu-search = Search
admin-menu-languages = Languages
admin-menu-security = Sign-in security
admin-menu-api-tokens = API tokens
admin-menu-agents = Agents
admin-is-too-long = is too long
admin-not-a-revision = is not a revision
admin-display-name-invalid = must start with a lowercase letter and contain only lowercase letters, digits and underscores
admin-display-presentation-saved = Saved the presentation “{ $label }”.
admin-display-entry-form-saved = Saved the entry form “{ $label }”.
admin-display-presentation-reset = Reset the presentation “{ $name }”.
admin-display-entry-form-reset = Reset the entry form “{ $name }”.
admin-jobs-retried = The job will run again.
admin-jobs-cancelled = The job was cancelled.
admin-jobs-cancel-requested = The job is running; its worker was asked to stop it.
admin-jobs-already-finished = The job had already finished.
admin-jobs-queue-paused = The queue { $queue } is paused. Jobs that run go on to their end.
admin-jobs-queue-was-paused = The queue { $queue } was paused already.
admin-jobs-queue-resumed = The jobs of the queue { $queue } run again.
admin-jobs-queue-not-paused = The queue { $queue } was not paused.
admin-jobs-purge-state = choose succeeded, dead or cancelled jobs to delete
admin-jobs-purged = Deleted { $count } { $state } { $count ->
    [one] job
   *[other] jobs
}.
admin-redirects-pruned = Deleted { $count } unused automatic { $count ->
    [one] redirect
   *[other] redirects
}.
admin-languages-saved = Saved the languages.
admin-languages-chosen = Saved your language.
admin-schedule-unpublish-after-publish = must be after the publish time
admin-schedule-saved = Saved the schedule.
admin-schedule-time-zone-saved = Saved the time zone of the site: { $zone }.
admin-schedule-time-zone-saved-planned = Saved the time zone of the site: { $zone }. { $planned ->
    [one] One planned change keeps its moment, which reads as another time now. See it under Content, Scheduled.
   *[other] { $planned } planned changes keep their moment, which reads as another time now. See them under Content, Scheduled.
}
admin-share-withdrawn = { $links ->
    [0] There was no link to withdraw.
    [one] Withdrew the link: it shows nothing any more.
   *[other] Withdrew { $links } links: they show nothing any more.
}
admin-share-settings-saved = { $days ->
    [one] New links that share a preview last one day at most.
   *[other] New links that share a preview last { $days } days at most.
}
admin-schedule-zone-changed = was entered in another time zone: the site has { $zone } now. Load the page again and check the times
admin-already-in-use = is already in use
admin-cannot-be-changed = cannot be changed
admin-listings-created = Created the listing { $label }.
admin-listings-saved = Saved the listing { $label }.
admin-listings-deleted = Deleted the listing.
admin-listings-type-not-covered = is not a type listings cover
admin-mail-suppressed-notice = No more mail will be sent to { $address }.
admin-mail-allowed = Mail to { $address } is allowed again.
admin-mail-not-suppressed = { $address } was not suppressed.
admin-mail-sender-asked = A link was sent to { $address }. The address can be used once somebody opened it there and pressed the button.
admin-mail-sender-removed = Packages can no longer send from { $address }. Messages already waiting are still sent.
admin-media-choose-file-notice = choose a file to upload
admin-media-visibility-invalid = must be public or private
admin-media-deleted = Deleted “{ $name }”.
admin-menus-created = Created the menu “{ $label }”.
admin-menus-saved = Saved the menu “{ $label }”.
admin-menus-deleted = The menu was deleted.
admin-paths-alias-set = The alias is now { $path }.
admin-paths-alias-deleted = The alias was deleted; its address now redirects to the page.
admin-paths-regenerating = Regenerating the aliases in the background; the progress is shown below.
admin-paths-patterns-saved = Saved the patterns of “{ $subtype }”.
admin-paths-settings-saved = Saved the path settings.
admin-people-created = Created { $name }.
admin-people-saved = Saved { $name }.
admin-people-deleted = Deleted { $name }.
admin-people-permissions-saved = Permissions saved.
admin-people-link-pending-only = only a pending sign-up has a link to send
admin-people-link-sign-up-closed = public sign-up is closed (accounts.registration), so no verification link is sent
admin-people-link-throttled = Too many requests for this address or from here: try again later.
admin-people-link-sent = A new verification link will be sent to { $email }.
admin-placements-saved = Saved the placements.
admin-plugins-choose-package = choose a plugin package to upload
admin-plugins-needs-review = { $name } { $version } needs review before it replaces the running version: review the update.
admin-plugins-active-needs-review = { $name } { $version } is active but needs review: grant its capabilities to enable it.
admin-plugins-installed = Installed { $name } { $version }.
admin-plugins-active-notice = { $name } { $version } is now active.
admin-plugins-unknown-capability = `{ $capability }` is not a capability
admin-plugins-update-discarded = Discarded the update to { $id }.
admin-plugins-enabled = Enabled { $name }.
admin-plugins-disabled = Disabled { $name }.
admin-plugins-uninstalled = Uninstalled { $id }.
admin-plugins-confirm-version = Confirm the version shown with the restrictions.
admin-plugins-key-revoked-notice = Revoked key { $fingerprint }. Nothing it signed will install or run.
admin-plugins-key-revoked-stopped = Revoked key { $fingerprint }. Stopped: { $stopped }. Security-critical ones keep denying until you disable or uninstall them.
admin-plugins-recovered = Recovered { $id } { $version }: it runs again with its restrictions, although { $signer } signed it.
admin-plugins-recovered-unsigned = Recovered { $id } { $version }: it runs again with its restrictions, although no key signed it.
admin-plugins-settings-saved = Saved the settings of { $id }.
admin-plugins-files-forbidden = you may not view this plugin's files
admin-redirects-created = { $source } now redirects.
admin-redirects-saved = Saved the redirect of { $source }.
admin-redirects-deleted = The redirect was deleted.
admin-roles-created = Created role { $label }.
admin-roles-saved = Saved role { $label }.
admin-roles-deleted = Deleted role { $label }.
admin-search-settings-saved = Saved the search settings; the index is being rebuilt.
admin-search-rebuilding = The search index is being rebuilt.
admin-stages-created = Created the stage set { $label }.
admin-stages-saved = Saved the stage set { $label }.
admin-stages-deleted = Deleted the stage set.
admin-stages-version-invalid = is `latest` or `live`
admin-stages-moved = Moved “{ $title }” ({ $stage }).
admin-structure-created = Created { $label }.
admin-structure-saved = Saved { $label }.
admin-structure-deleted = Deleted { $label }.
admin-structure-renamed = Renamed { $label } to `{ $name }`; its content, permissions and role grants moved with it.
admin-terms-set-created = Created the term set { $label }.
admin-terms-tree-conflict = a term was changed by someone else meanwhile; reload and arrange again
admin-terms-tree-saved = Saved the arrangement of { $label } ({ $moved } moved).
admin-text-formats-invalid-document = is not a text format: { $error }
admin-text-formats-role-unknown = `{ $role }` is not a role
admin-text-formats-saved = Saved the text format “{ $label }”.
admin-text-formats-saved-widened = Saved the text format “{ $label }”; it now { $widening }.
admin-text-formats-access-saved = Saved who may use “{ $label }”.
admin-text-formats-unknown = is not a text format
admin-themes-unknown = `{ $theme }` is not a theme
admin-themes-used-notice = The site now uses the theme { $theme }.
admin-themes-built-in-notice = The site now uses the built-in look.
admin-themes-previewing-notice = You are previewing the theme { $theme }. Only you see it, in this session.
admin-themes-preview-ended = The preview has ended.
admin-themes-settings-saved = Saved the settings of the theme { $theme }.
admin-themes-not-running = It is enabled but not running on this server; the site log has the reason.
admin-translations-forbidden = you may not translate this item into `{ $code }`
admin-two-step-recovery-used = You signed in with a recovery code; { $count } left. Set up new codes on the sign-in security page.
admin-two-step-setup-cancelled = The new authenticator was not set up.
admin-own-session-ended = That session has ended.
admin-own-sessions-ended = You are signed out everywhere but in this browser.
admin-two-step-no-code-needed = This account needs no enrolment code: it has an authenticator app, no role of it requires one, or it is not active.
admin-two-step-off = Two-step sign-in is off.
admin-two-step-password-needed = Enter your current password to confirm this change.
admin-two-step-reset = Two-step sign-in of { $name } was reset.
admin-two-step-none = { $name } had no two-step sign-in.
admin-two-step-stepped-up = Confirmed. Now make the change again; for ten minutes you will not be asked.
admin-view-field-name-invalid = must be a key (lowercase letters, digits, underscores)
admin-view-field-type-unknown = is not a field type
admin-view-cardinality-invalid = must be at least 1, or unlimited
admin-view-settings-not-object = must be an object
admin-permission-structure-administer = Administer content structure
admin-permission-structure-administer-description = Create, change, rename and delete subtypes and their fields — which deletes the values of removed fields and the grants of deleted subtypes — also through configuration import and export (`subtype.*`).
admin-permission-config-administer = Administer site configuration
admin-permission-config-administer-description = Change the site name and front page, and use configuration export and import (`system.site`). Content structure and plugin settings in an archive also need their own permissions.
admin-permission-assistant-use = Use the plugin-authoring assistant
admin-permission-assistant-use-description = Send instructions to the configured AI model provider (incurs cost).
admin-permission-plugin-administer = Administer plugins
admin-permission-plugin-administer-description = Install, enable (granting capabilities), disable and uninstall plugins, and change plugin settings — including secrets such as API tokens — also through configuration import and export (`plugin.*`).
admin-permission-jobs-administer = Administer background jobs
admin-permission-jobs-administer-description = See every queued, running and finished background job (its type, queue, attempts, error and summary — never its payload), retry, cancel and delete jobs, and see the schedules. Jobs send email and run maintenance, so this reaches everything they do.
admin-permission-cache-administer = Administer the cache
admin-permission-cache-administer-description = See what the cache holds and clear every cache on every instance: the site is slower until it warms up again.
admin-permission-mail-administer = Administer outbound mail
admin-permission-mail-administer-description = See how mail is sent and the state of the mail queue, and stop or allow mail to an address (the suppression list). Mail carries account links, so this reaches every address the site writes to.
admin-permission-audit-view = View the audit log
admin-permission-audit-view-description = Read every recorded change of accounts, credentials, roles, permissions and configuration: who made it, from where, and what changed.
admin-menu-personal-data = Personal data
admin-personal-erased = Erased. Records: { $records }. Queued messages: { $messages }. Jobs: { $jobs }. Files: { $files }. Other values: { $values }.

# Browsing for plugins.
admin-browse-daily-off = This site no longer looks for updates on its own.
admin-browse-daily-on = This site now looks for updates once a day.
admin-browse-installed = Fetched { $name } { $version }. See what it asks for, then enable it.
admin-browse-looked = This is the newest list.
admin-browse-to-review = Fetched { $name } { $version }. It needs your review before it replaces the running version.
admin-browse-waits = Fetched { $name } { $version }. It becomes active on its own once it is old enough, or approve it now.
admin-media-films-saved = The films of outside services were saved.
admin-renditions-invalid = not a rendition: { $error }
admin-renditions-saved = The rendition { $name } was saved.
admin-renditions-deleted = The rendition { $name } was deleted.

## What plugins do to the whole site.
admin-plugin-site-links-ended = The private links no longer work.

# Agents.
admin-agent-made = Made the agent { $name }. Give it a token next.
admin-agent-budgets-saved = Saved the budgets of { $name }.
admin-agent-paused = Paused { $name }: its next request is refused.
admin-agent-resumed = { $name } may work again.
admin-agent-deleted = Deleted { $name }; its tokens have ended.
admin-agents-all-paused = Every agent is paused.
admin-agents-all-resumed = Agents may work again, except those paused by themselves.

# The approval inbox, and undo from the audit log.
admin-menu-approvals = Approvals
admin-approvals-ran = Approved: { $tool } has run.
admin-approvals-refused = Refused the request.
admin-approvals-enabled = API tokens may now ask for approval.
admin-approvals-disabled = API tokens may not ask any more, and every waiting request has ended.
admin-audit-undone = The change is undone.
admin-audit-undone-partly = The change is undone. { $left }

## Imports.
admin-imports-rolling-back = The import is being rolled back.

# The site assistant.
admin-menu-previews = Previews
admin-menu-site-assistant = Site assistant
admin-site-assistant-will-stop = The plan stops after the step it is at.
