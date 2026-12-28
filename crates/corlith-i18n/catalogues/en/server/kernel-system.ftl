### Text the kernel shows to people: refusals of the authority gate, permission titles, API messages, configuration imports and account notices.

# Browsing for plugins.
kernel-browse-daily-off = This site’s settings do not let it look for updates on its own (plugins.catalogue.daily_look).
kernel-browse-no-catalogue = This site has no list of plugins to install from. Look for it again on the page Browse.
kernel-browse-not-offered = This version is not on offer for your site any more. Open the plugin again to see what is.
kernel-browse-not-opened = An administrator must first open the page Browse, which says whom your server will ask.
kernel-browse-off = Browsing for plugins is switched off in this site’s settings (plugins.catalogue.enabled).
kernel-browse-package-differs = The file is not the one the list describes, so it was not opened and nothing was installed. Try again later; if it stays so, tell whoever runs the list.
kernel-browse-package-unreachable = The plugin’s file could not be fetched. Nothing was installed. Try again later.

kernel-access-subtype-create = { $subtype }: create new
kernel-access-subtype-delete-any = { $subtype }: delete any
kernel-access-subtype-delete-own = { $subtype }: delete own
kernel-access-subtype-edit-any = { $subtype }: edit any
kernel-access-subtype-edit-own = { $subtype }: edit own
kernel-access-subtype-translate-any = { $subtype }: translate any
kernel-access-subtype-translate-own = { $subtype }: translate own
kernel-access-delete-also = deleting this would also delete “{ $title }”, which you may not delete
kernel-access-no-stages = this content type has no stages
kernel-access-publish-translation = only someone who may edit the original may publish a translation of an unpublished item
kernel-revert-unreviewed-version = This version was saved for review and never published, so it cannot be restored.
kernel-access-refused-create = you may not create this { $subtype }
kernel-access-refused-delete = you may not delete this { $subtype }
kernel-access-refused-edit = you may not edit this { $subtype }
kernel-access-refused-translate = you may not translate this { $subtype } into `{ $language }`
kernel-access-view-published = { $label }: view published
kernel-access-view-unpublished = { $label }: view unpublished
kernel-access-view-unpublished-description = See unpublished items of every subtype, whoever owns them.
kernel-api-fields-hidden = this content type hides fields from some callers: its fields cannot be filtered or sorted on
kernel-api-field-not-offered = is not offered to you by this content type's entry form
kernel-items-field-too-large = is too large: at most { $bytes } bytes, and at most { $values } values
kernel-items-stale-revision = The item was changed since the revision named: read it again and make your change against its latest revision.
kernel-paths-menu-changed = The menu was changed since it was read: read it again and make your change on the menu as it is now.
kernel-items-revert-publishes = restoring this revision would publish the item or take it down: publish or unpublish it first, then restore it
kernel-keys-form = a key is lower-case letters, digits and `_`, starting with a letter
kernel-keys-taken-by = “{ $title }” has this key already: every item of a type has its own
kernel-keys-not-free = this key is not free: an item of this type has it or had it, and a key is never given to another item
kernel-keys-of-the-original = a translation has the key of the item it translates: set it there
kernel-keys-retired = an item of this type had this key: a key is never given to another item
kernel-keys-permission = giving an item its key needs the permission `content.set_keys`
kernel-keys-replace-needs-rekey = this item has a key already: changing it retires the old one for ever, which `content.rekey` (or `term.rekey`) does, with confirmation
kernel-keys-not-retired = an item has this key now: only a retired key is released
kernel-system-permission-set-keys = Give content items and terms their keys
kernel-system-permission-set-keys-description = Set or change the stable key that tools and content files name an item or a term by. Whoever holds it decides what a key names.
kernel-system-permission-set-dates = Set creation dates on import
kernel-system-permission-set-dates-description = Say when an item an import creates was made, as its content file gives it.
kernel-system-permission-content-files = Load and write content files
kernel-system-permission-content-files-description = Export the site's keyed content to a directory of files, and load such a directory into the site (`corlith content export`, `import`, `prune`): the tools read every item, unpublished and hidden ones included, past every item's access rules, and write any. They run for the command line's operator only, whoever else holds this permission (an administrator holds every one).
kernel-system-permission-imports = Import a site and see what imports did
kernel-system-permission-imports-description = Read the runs of `corlith import` and their messages, which name items of the old site, unpublished ones included. And roll an import back on its page, once the password is confirmed, which deletes what it made and nobody changed since. An import is run on the command line only, by the site's operator, whoever else holds this permission.
kernel-api-field-shared = is shared by every language: change it on the item itself, not in a translation
kernel-api-language-unknown = `language` names none of this site's enabled languages
kernel-api-page-with-cursor = page through the results with `cursor`
kernel-api-source-when-added = is chosen when the translation is added
kernel-api-title-needed = is required to add a translation
kernel-api-translation-forbidden = You may not change this translation.
kernel-api-translation-move-later = add the translation first, then make a move with a change of it
kernel-api-given-once = `{ $key }` may be given only once
kernel-api-idempotency-key = 1 to 64 letters, digits, `-`, `_`, `.` or `:`
kernel-api-no-body = This operation takes no body.
kernel-api-param-is-id = `param` is an id
kernel-api-param-required = `param` is required by this listing
kernel-api-param-unused = this listing takes no `param`
kernel-api-path-once = `path` may be given only once
kernel-api-path-required = `path` is required
kernel-api-path-shape = `path` is a path on this site, starting with `/`
kernel-api-permission-administer = Administer API tokens
kernel-api-permission-administer-description = See and revoke every account's API tokens. Making tokens for another account needs full authority (administrators, the command line).
kernel-api-permission-own = Use API tokens
kernel-api-permission-own-description = Make and revoke one's own tokens for the web API. A token acts as its owner (narrowed to its scope, if it has one) until it expires or is revoked.
kernel-api-q-required = `q` is required
kernel-api-q-too-long = `q` is too long
kernel-api-query-invalid = the query is not valid
kernel-api-query-problem = `{ $key }` { $problem }
kernel-api-query-string-invalid = the query string is not valid
kernel-api-referenced = Something references this item, so it cannot be deleted while it does.
kernel-api-revoke-needs-token = Only a request made with an API token can revoke it.
kernel-api-search-accounts-permission = Searching accounts needs the permission to administer users.
kernel-api-tokens-active-only = API tokens are made only for active accounts
kernel-api-tokens-needs-permission = Making API tokens needs the `{ $permission }` permission.
kernel-api-tokens-narrowed-needs-scopes = A token acting within a scope can only make tokens with scopes, each within its own.
kernel-api-tokens-others-only-by-admins = Only administrators can make API tokens for another account.
kernel-api-tokens-too-many = an account may hold at most { $max } active API tokens; revoke one first
kernel-api-type-values = `type` is `content` or `term`
kernel-api-unknown-parameter = unknown query parameter `{ $key }`
kernel-api-version-values = is `latest` or `live`
kernel-api-write-permission = Changing content needs the permission to use the administration interface.
kernel-body-too-large = The request is larger than this site accepts ({ $limit }). Choose a smaller file.
kernel-form-too-large = The form sent more than the { $limit } it may. Nothing was saved. Shorten what you entered and send it again.
kernel-subtype-rename-same = the new name is the current name
kernel-subtype-rename-taken = a subtype named `{ $name }` already exists
kernel-config-choose-archive = choose a configuration archive to upload
kernel-config-document-problem = { $name }: { $problem }
kernel-config-import-needs = importing `{ $name }` needs the permission `{ $permission }`
kernel-config-invalid-yaml = { $name }: invalid YAML: { $error }
kernel-config-not-a-plugin-setting = { $name }: not a plugin setting (`{ $form }`)
kernel-config-not-imported = { $name }: not configuration this site imports (no registered schema)
kernel-config-too-many = a site has at most { $max } documents named `{ $prefix }…`: this import would leave it with more
kernel-config-plugin-not-installed = { $name }: plugin `{ $id }` is not installed here
kernel-config-plugin-secret = { $name }: a secret is not imported; enter it on the plugin’s settings page (`{ $redacted }` keeps the one stored here)
kernel-config-secret-redacted = { $name }: the secret was redacted and is not set here
kernel-config-only-missing = not among the documents given: { $names }
kernel-config-site-local = { $name }: describes the installation it came from and cannot be imported
kernel-events-permission = See operational events
kernel-events-permission-description = See the events page: warnings and errors, failed jobs and mail, plugin faults and throttled sign-ins, with their details. These can name accounts' networks, plugins and the site's inner workings, so this is restricted.
kernel-extract-content-type = Expected request with `Content-Type: application/json`
kernel-governance-account-beyond-actor = You can only change accounts whose roles you could assign yourself: every permission they confer held by you, none of them restricted.
kernel-governance-admin-account = Only administrators can change an administrator's account.
kernel-governance-admin-flag = Only administrators can change whether a role is an administrator role.
kernel-governance-admin-role-delete = Only administrators can delete an administrator role.
kernel-governance-admin-role-grants = An administrator role holds every permission; its grants are not kept, so they cannot be changed.
kernel-governance-admin-roles-only-by-admins = Only administrators can assign or remove administrator roles.
kernel-governance-admin-two-step-mark = Only administrators can change whether a role an administrator holds (the authenticated role included) requires two-step sign-in.
kernel-governance-anonymous-restricted = Restricted permissions cannot be granted to visitors who are not signed in.
kernel-governance-authenticated-restricted = Granting a restricted permission to every signed-in user needs confirmation.
kernel-governance-cannot-assign = `{ $name }` cannot be assigned
kernel-governance-code-required = Enter a code from your authenticator app, or one of your recovery codes.
kernel-governance-last-admin = The site must keep at least one active administrator.
kernel-governance-last-admin-delete = the last active administrator cannot be deleted
kernel-governance-last-role-administrator = The site must keep at least one active account that can administer roles.
kernel-governance-named-reason = `{ $name }`: { $reason }
kernel-governance-needs-permission = This change needs the `{ $permission }` permission.
kernel-governance-no-authority = This actor cannot change accounts, roles or permissions.
kernel-governance-not-an-authority-tool = This tool does not declare that it changes who may do what, so it cannot.
kernel-governance-read-only-tool = This tool only reads, so it cannot change anything.
kernel-governance-not-a-role = is not a role
kernel-governance-not-declared = `{ $id }` is not a declared permission
kernel-governance-not-held = You can only grant permissions you hold yourself.
kernel-governance-only-your-own = Only the account itself changes its own two-step sign-in.
kernel-governance-pending-no-roles = A pending sign-up gets roles only once its address is confirmed (or you make it active): until then anyone who knows the address can ask for a fresh confirmation link.
kernel-governance-pending-only-by-sign-up = Only a self-registration is pending; choose active or blocked.
kernel-governance-reason-list = { $reason } ({ $list })
kernel-governance-required-stays = Your role requires two-step sign-in: replace the authenticator instead of removing it.
kernel-governance-restricted-by-admins = Only administrators can grant restricted permissions.
kernel-governance-revoke-not-held = You can only revoke permissions you hold yourself.
kernel-governance-enrolment-credentials = This account must still set up two-step sign-in: changing its address or password needs the `user.two_step.reset` permission.
kernel-governance-step-up-needed = Confirm it is you (your password, and a code from your authenticator app if you use one) to make this change.
kernel-governance-revoke-restricted-by-admins = Only administrators can revoke restricted permissions.
kernel-governance-role-beyond-actor = You can only assign or remove roles whose permissions you hold yourself and that carry no restricted permission.
kernel-governance-role-built-in = role `{ $name }` is built in and cannot be deleted
kernel-governance-role-change-beyond-actor = You can only change or delete roles whose permissions you hold yourself and that carry no restricted permission.
kernel-governance-role-not-held = The account does not have the role `{ $name }`.
kernel-address-already-confirmed = Your address is confirmed already.
kernel-address-already-yours = is your address already
kernel-address-unconfirmed-updates = Confirm your address first.
kernel-governance-self-block = You cannot block your own account.
kernel-governance-self-delete = You cannot delete your own account.
kernel-governance-self-demote = You cannot remove your own administrator access.
kernel-governance-self-lockout = You cannot remove your own access to this page.
kernel-governance-titled-reason = { $title }: { $reason }
kernel-governance-trusted-roles-only = Uploading and managing files can be granted only to roles an administrator assigns, never to every signed-in user or to visitors: anyone can become a signed-in user where sign-up is open.
kernel-plugin-address-placeholders = must have the changing parts of the page, once each and nothing else in braces: { $names }
kernel-plugin-address-reserved = must not start with “{ $segment }”: the site uses it
kernel-plugin-address-shape = must be a path such as /events: small letters, digits, hyphens and underscores
kernel-plugin-address-used = is already the address of another plugin's page: { $address }
kernel-plugin-busy = This part of the site has too much to do at the moment. Nothing was changed. Try again in a few seconds.
kernel-plugin-form-entries = Add or remove entries: there are too many or too few.
kernel-plugin-form-expired = This form was open for a long time. Your answers are still here: please send it again.
kernel-plugin-form-file-again = Please choose the file again: a page cannot keep it.
kernel-plugin-form-file-size = This file is too large. It can be up to { $max } MB.
kernel-plugin-form-file-type = This type of file is not accepted. Choose one of these: { $types }.
kernel-plugin-form-files = Choose at most { $max } files.
kernel-plugin-form-invalid = What was sent could not be read.
kernel-plugin-form-none-chosen = Nothing was chosen. Go back and choose at least one row.
kernel-plugin-form-refused = What was sent was not accepted, because it does not come from a page you opened here. Go back, reload the page and try again.
kernel-plugin-form-refused-title = Not sent
kernel-plugin-form-required = Please fill this in.
kernel-plugin-form-too-fast = That was very quick. Please check your answers and send the form again.
kernel-plugin-form-too-long = This is too long.
kernel-plugin-form-trapped = A field that must stay empty was filled in, perhaps by your browser. Go back, clear it and try again.
kernel-plugin-form-value = This does not look right. Please check it.
kernel-plugin-page-busy = Too many requests came from your connection. Try again in { NUMBER($seconds, useGrouping: "false") } seconds.
kernel-plugin-page-busy-title = Please wait a moment
kernel-plugin-page-full = Too much is being sent to this site at the moment. Try again in { NUMBER($seconds, useGrouping: "false") } seconds.
kernel-plugin-page-slow = The request arrived too slowly. Please try again, perhaps with a smaller file.
kernel-plugin-page-leaving = You are being taken to { $host }.
kernel-plugin-page-leaving-link = Continue to { $host }
kernel-plugin-page-leaving-title = Continue at { $host }
kernel-plugin-paused = This part of the site failed several times and is paused for a moment. Nothing was changed. Try again in a minute.
kernel-plugin-piece-setting = is not a value this setting takes
kernel-plugin-piece-unknown = “{ $plugin }” has no piece “{ $name }”
kernel-plugin-unfinished = This took too long and was stopped. A part of it may be done: look first, then try the rest again in smaller portions.
kernel-plugins-acknowledge-each = This change removes these restrictions: { $restrictions }. Acknowledge each of them to go ahead.
kernel-plugins-acknowledge-nothing = This change removes no restrictions; there is nothing to acknowledge.
kernel-plugins-capability-admins-only = only administrators can grant it
kernel-plugins-capability-needs = `{ $capability }`: you can only grant what you hold yourself; it needs { $needed }
kernel-plugins-confirm-each = { $id } is security-critical: disabling or uninstalling it removes these restrictions: { $restrictions }. Confirm each of them to go ahead.
kernel-plugins-confirm-nothing = { $id } is not security-critical: there is nothing to confirm.
kernel-plugins-key-format = a publisher key is 64 hex digits
kernel-plugins-ledger-adopt-admin-only = Only administrators can adopt the publisher ledger.
kernel-plugins-not-a-plugin-administrator = You cannot administer plugins.
kernel-plugins-not-a-setting = `{ $key }` is not a setting of plugin `{ $id }`
kernel-plugins-not-a-version = `{ $version }` is not a version
kernel-plugins-password-required = Enter your current password to confirm this change.
kernel-plugins-recover-admin-only = Only administrators can recover a plugin version.
kernel-plugins-recover-reason-required = Say why this version is recovered.
kernel-plugins-removal-admin-only = Only administrators can disable, uninstall or change the settings of a plugin that restricts access: removing a restriction needs more authority than adding one.
kernel-plugins-removing-restrictions-admin-only = Only administrators can run a version that removes restrictions: removing a restriction needs more authority than adding one.
kernel-plugins-revoke-key-admin-only = Only administrators can revoke a publisher key.
kernel-plugins-revoke-reason-required = Say why the key is revoked.
kernel-plugins-stale-state = Plugins were changed elsewhere (by another server or the command line) since this page was loaded. The list has been refreshed; please try again.
kernel-plugins-wrong-password = This is not your current password.
kernel-site-front-page-subtype = is not a content subtype
kernel-site-home-page-form = is not an item or a listing
kernel-site-home-page-item = is not a published content item
kernel-site-home-page-listing = is not a listing with a page of its own that works without a value in its address
kernel-site-invalid-settings = is not valid site settings: { $error }
kernel-site-name-length = must be 1 to { $max } characters
kernel-site-slogan-length = must be at most { $max } characters, without line breaks
kernel-site-unknown-document = is not a configuration document this site knows
kernel-step-up-throttled = Too many attempts. Try again in { NUMBER($seconds, useGrouping: "false") } seconds.
kernel-own-session-gone = That session has already ended.
kernel-two-step-change-code-issued = An administrator made an enrolment code for your account. Whoever has it and your password can set up an authenticator app for your account.
kernel-two-step-change-session-ended = One of the places where your account was signed in was signed out from your sign-in security page.
kernel-two-step-change-sessions-ended = Your account was signed out everywhere but in one browser, from your sign-in security page, and its API tokens no longer work.
kernel-two-step-change-code-used = One of the recovery codes of your account was used; { $left } are left.
kernel-two-step-change-new-codes = New recovery codes were made for your account; the old ones no longer work.
kernel-two-step-change-replaced = The authenticator app of your account was replaced, and new recovery codes were made.
kernel-two-step-change-reset = An administrator reset the two-step sign-in of your account: its authenticator app and recovery codes were removed.
kernel-two-step-change-key-reset = The site's two-step key was replaced: your authenticator app and recovery codes no longer work and were removed. Set up two-step sign-in again.
kernel-two-step-change-turned-off = Two-step sign-in was turned off for your account: its authenticator app and recovery codes were removed.
kernel-two-step-change-turned-on = Two-step sign-in was turned on for your account: an authenticator app was set up.
kernel-two-step-change-wrong-codes = Your password was used to sign in, but { $failures } wrong two-step codes were entered after it today.
kernel-two-step-change-wrong-codes-locked = Your password was used to sign in, but { $failures } wrong two-step codes were entered after it today: until tomorrow your account signs in only with a recovery code.
kernel-two-step-sign-in-again = Your sign-in took too long or was not started here. Log in again.
kernel-system-permission-status = See the site's status and routes
kernel-system-permission-status-description = Read the site's version, database and migration state, storage, mail, jobs, search and cache backend, where scheduled backups go and how they stand, and every route with what it needs (the tools `site.status` and `routes.list`). It describes how the site is run, so it is restricted.
kernel-plugin-mail-unsubscribe = Unsubscribe
kernel-plugin-mail-unsubscribe-question = Stop receiving these messages?
kernel-plugin-mail-unsubscribed = You will not receive these messages any more.
kernel-plugin-mail-unsubscribe-failed = You could not be unsubscribed. Please try again later.
kernel-mail-sender-invalid = This is no e-mail address.
kernel-mail-sender-own = This is the site's own address already.
kernel-mail-sender-known = It is confirmed already.
kernel-mail-sender-suppressed = No mail is sent to this address, so its link would not arrive. Allow it again first.
kernel-mail-sender-most = A site has at most { $most } senders.
kernel-mail-sender-subject = May { $site } send mail from this address?
kernel-mail-sender-text = An administrator of { $site } wants its mail to be from { $address }. If you agree, confirm it within { $days } days. If you do not know why you get this message, do nothing.
kernel-mail-sender-button = Confirm the address
kernel-mail-sender-question = Let the site send mail from your address?
kernel-mail-sender-done = Thank you. The site may now send mail from your address.
kernel-mail-sender-over = This link does not work any more. Ask the site's administrator for a new one.
kernel-mail-sender-failed = The address could not be confirmed. Please try again later.
kernel-plugin-challenge-number = { $n ->
    [1] one
    [2] two
    [3] three
    [4] four
    [5] five
    [6] six
    [7] seven
    [8] eight
    [9] nine
    [10] ten
    [11] eleven
    [12] twelve
    [13] thirteen
    [14] fourteen
    [15] fifteen
    [16] sixteen
    [17] seventeen
   *[18] eighteen
}
kernel-plugin-challenge-question = To show that a person is sending this: how much is { $a } plus { $b }?
kernel-plugin-challenge-continue = Continue
kernel-plugin-challenge-hint = A number or a word. Your browser may answer for you.
kernel-plugin-challenge-wrong = That was not the answer. Please answer the new question and send the form again.
kernel-plugin-challenge-again = Please answer the question again: this one was used already or is too old.
kernel-plugin-upload-required = Choose a file.
kernel-plugin-upload-count = At most { $max } files.
kernel-plugin-upload-json = This is not a JSON file, or it is damaged.
kernel-plugin-upload-type = Files of these types are taken: { $types }.
kernel-plugin-upload-size = A file may have at most { $max } bytes.
kernel-plugin-upload-grown = The picture is rewritten without its hidden details, and is then larger than { $max } bytes. Choose a smaller one.
kernel-plugin-upload-too-many = You have sent too many files today. Please try again tomorrow.
kernel-plugin-upload-full = Files cannot be received at the moment.
kernel-plugin-connection-settings = Fill in the setting “{ $setting }” first.
kernel-plugin-connection-attempt = This sign-in was not started here, took too long, or was used already. Start it again.

## What a plugin closed.
kernel-plugin-gate-wrong = That is not the password.
kernel-plugin-gate-wait = Too many tries. Please wait { $seconds ->
    [one] { NUMBER($seconds, useGrouping: "false") } second
   *[other] { NUMBER($seconds, useGrouping: "false") } seconds
  }.
kernel-plugin-gate-days = must be 1 to { $max } days
kernel-plugin-gate-password = Enter the password
kernel-plugin-gate-sign-in = Sign in

# Maintenance mode and deploys.
kernel-system-permission-maintenance = Turn maintenance mode on and off, and use the site during it
kernel-system-permission-maintenance-description = While the site is in maintenance, visitors and everyone without this permission are told to come back later. Whoever holds it can use the whole site meanwhile, and turn maintenance on and off.
kernel-system-permission-deploy = Record deploys
kernel-system-permission-deploy-description = Mark a one-time step of an upgrade as done, or as to be done again (the tools `deploy.mark` and `deploy.run`; a deploy itself runs from the command line only).
kernel-maintenance-title = We’ll be back soon
kernel-maintenance-text =
    { $minutes ->
        [one] This site is being worked on and is not available right now. Please try again in about { $minutes } minute.
       *[other] This site is being worked on and is not available right now. Please try again in about { $minutes } minutes.
    }
kernel-maintenance-sign-in = Sign in to manage the site

## Agents: identities beside people, with an owner, tokens and budgets.
kernel-agents-permission = Administer agents
kernel-agents-permission-description = See every agent, pause and delete any, and make agents, tokens and budgets for oneself. For another account’s agents, making and resuming take an administrator.
kernel-agents-not-by-one = An agent cannot make or change agents, tokens or budgets.
kernel-agents-only-itself = An agent can read about itself, and about no other agent.
kernel-agents-name-form = lowercase letters, digits, `-` and `_`, beginning with a letter or a digit; at most { $max } characters
kernel-agents-name-taken = this name is taken; a deleted agent keeps its name
kernel-agents-active-owner = the owner must be an active account
kernel-agents-too-many = an account may own at most { $max } agents; delete one first
kernel-agents-budget-range = between 0 and { $max }
kernel-agents-owner-or-admin = Only the agent’s owner or an administrator can do this.
kernel-agents-paused-by-another = Somebody else paused this agent: an administrator must resume it.
kernel-agents-resume-all-admin = Only administrators can resume all agents.
kernel-agents-paused = This agent is paused. The site’s administrators can resume it.
kernel-agents-all-paused = Every agent of this site is paused. The site’s administrators can resume them.
kernel-agents-calls-used-up = This agent has used up its calls for this minute.
kernel-agents-changes-used-up = This agent has used up its changes for today.
kernel-agents-tokens-used-up = This agent has too few model tokens left today for this request.
kernel-agents-model-unattributed = This work does not say on whose behalf it asks a model, so it was refused.

# The first administrator of a new site.
kernel-first-run-taken = This site has an account already: it is set up.
kernel-first-run-another = Another setup has begun with this database. Go on with that one, or use an empty database.
kernel-first-run-ended = This site was set up before. Make an account with `corlith user create`.

## The approval inbox: what an API token may not do, it may ask a person for.
kernel-system-permission-approvals = Decide what API tokens ask for
kernel-system-permission-approvals-description = See what waits for a person, and approve or refuse it. Approving makes the call yourself, so it also takes the permissions of what is asked for.
kernel-approvals-only-tokens-ask = Only an API token asks for approval: a person makes the call themselves.
kernel-approvals-only-a-person = Only a person can decide this.
kernel-approvals-enable-admin = Only administrators can let API tokens ask for approval.
kernel-approvals-off = This site takes no requests for approval. An administrator can turn them on.
kernel-approvals-too-long = at most { $max } characters
kernel-approvals-too-large = at most { $max } bytes
kernel-approvals-too-many = At most { $max } requests may wait at once. Wait until some are decided.
kernel-approvals-full = Too many requests wait on this site. Try again later.
kernel-approvals-not-waiting = This request waits no more ({ $state }).
kernel-approvals-asker-gone = Whoever asked may not do this any more, so the request has ended.
kernel-approvals-plan-changed = What this request would do has changed since it was shown. Nothing was run: look at it again.
kernel-approvals-changed-while-running = Something changed while the request was approved. Nothing was run, and the request has ended.
# What the site itself says of a request (`corlith_kernel::told`).
kernel-told-type = Type
kernel-told-title = Title
kernel-told-published = Published
kernel-told-published-value = { $published ->
    [yes] yes
   *[no] no
}
kernel-told-review = In review
kernel-told-review-value = a changed version of it waits for review
kernel-told-address = Address
kernel-told-no-address = it has no page of its own
kernel-told-languages = Languages
kernel-told-languages-more = { $languages }, and { $count } more that you may not see
kernel-told-owner = Owner
kernel-told-no-owner = nobody
kernel-told-owner-unseen = somebody you may not see
kernel-told-menus = Links in menus
kernel-told-menus-value = { $menus }: they stay in the menu and are shown no more
kernel-told-then = What follows
kernel-told-unpublished = Visitors see neither it nor its translations any more. What refers to it stays as it is and shows it no more.
kernel-told-unpublished-review = Visitors see neither it nor its translations any more. What refers to it stays as it is and shows it no more. Only the published version is taken down: its newer version in review stays there, and can still be published.
kernel-told-move = Stage move
kernel-told-note = Note
kernel-told-deleted = It is deleted for good with its revisions and its translations. Its address and the redirects to it are given up. Content that shows it inside its text stays as it is and shows nothing in its place.
kernel-told-key = Key
kernel-told-key-none = none so far
kernel-told-key-retired = { $key }, which is retired for ever: no other item can take it
kernel-told-key-new = New key
kernel-told-not-all = This removes more than the item itself, and you may not delete all of it.
kernel-told-removes = Deleted with it: { $title } ({ $kind }, { $language }, { $published ->
    [yes] published
   *[no] not published
})
kernel-told-changes = Changed: { $title } ({ $kind }) loses its reference to what is deleted
kernel-told-moves-up = Changed: { $title } ({ $kind }) moves to the top of its set
kernel-told-unseen-removes = Deleted with it, and you may not see it: { $count } ({ $kind })
kernel-told-unseen-changes = Changed, and you may not see it: { $count } ({ $kind })
kernel-told-menu = Menu
kernel-told-link-title = Link
kernel-told-link-untitled = without a title of its own
kernel-told-link-target = Leads to
kernel-told-link-item = { $title } ({ $kind })
kernel-told-link-unseen = an item you may not see
kernel-told-link-gone = an item that is gone
kernel-told-link-key = { $key }, which names nothing you may see
kernel-told-link-shown = Shown
kernel-told-link-shown-value = { $shown ->
    [yes] yes
   *[no] no
}
kernel-told-link-above = Below
kernel-told-link-top = nothing: it is at the top of the menu
kernel-told-link-below = Links below it
kernel-told-link-nothing-below = none
kernel-told-quoted = “{ $text }”
kernel-told-another-type = another type
kernel-told-unseen-hides = Taken down with it, and you may not see it: { $count } of its translations
kernel-told-addresses = Addresses
kernel-told-addresses-value = { $count } given up for good
kernel-told-redirects = Redirects
kernel-told-redirects-value = { $count } that lead to what is deleted, removed for good
kernel-told-keys = Keys
kernel-told-keys-value = { $count } of what is deleted with it, retired for ever
kernel-told-files = Files
kernel-told-files-value = { $count } that nothing else uses, removed for good after a while
kernel-told-embeds = Shown inside
kernel-told-embeds-value = { $count } of the items that stay: they show nothing in its place
kernel-approvals-too-much = This would remove or change more than { $max } things at once, which cannot be asked for.
kernel-approvals-unseen = This also removes or changes what you may not see. Somebody who may see all of it has to decide.

## Undo from the audit log.
kernel-undo-changed-since = This was changed again since the record. Undo the later change first, or change it by hand.
kernel-undo-only-a-person = Only a person can undo a recorded change.
kernel-undo-hidden = The record is hidden from you, so you cannot undo it.
kernel-undo-deleted = What was deleted is not kept, so it cannot be put back from here.
kernel-undo-credential = Passwords, tokens, sessions and keys are not put back: make new ones.
kernel-undo-not-kept = The record does not hold what was there before.
kernel-undo-own-page = Changes of this kind are undone where they are made.
kernel-undo-event = This records that something happened: there is no change to undo.
kernel-undo-structure = Changing a content type back could drop what its items hold. Change it by hand.
kernel-undo-history = The item’s own history is where an earlier state is put back.
kernel-undo-unknown = This version does not know this kind of record.
kernel-undo-translation-left = The translation into { $language } does not come back: { $why }
kernel-undo-translation-unrecorded = the record of the deletion does not hold it, because not everybody who may read that record may read the translation.

# --- The site assistant -------------------------------------------------------------------

kernel-system-permission-previews = See the previews of the site
kernel-system-permission-previews-description = See which previews there are, how long they last, and the names of what differs between them and the site, also of items and settings the account cannot see itself, so this is restricted.
kernel-system-permission-site-assistant = Use the site assistant
kernel-system-permission-site-assistant-description = Describe in plain language what the site should have, and get a plan to carry out. What is typed, and what the assistant reads of the site, goes to the language model this site is set up with. A plan does only what the person may do themselves.
kernel-site-assistant-off = The site assistant is not available on this site.
kernel-site-assistant-only-a-person = Only a person who is signed in can use the site assistant.
kernel-site-assistant-not-offered = `{ $tool }` is not among what the assistant may put in a plan.
kernel-site-assistant-no-such-field = the type that the plan makes has no field “{ $field }”
kernel-site-assistant-busy = The assistant is still at work for you, perhaps in another window. Wait until it has finished, or stop it.
kernel-site-assistant-cleared = The conversation was cleared meanwhile, so the answer was not kept.
kernel-site-assistant-gone = There is no plan any more. Conversations are deleted a day after their last change.
kernel-site-assistant-plan-changed = The plan, or the site, has changed since it was shown. Nothing was carried out. Look at the plan as it is now.
kernel-site-assistant-step-refused = A step of the plan cannot be carried out. Remove it first.
kernel-site-assistant-changed-while-running = The site changed since this step was shown, so it was not carried out.
kernel-site-assistant-fault = The site could not do this because of a fault of its own. The log of the server says more.
kernel-site-assistant-account-gone = The account may no longer do this: it was signed out or blocked meanwhile.
kernel-site-assistant-message-empty = Say what you want of your site.
kernel-site-assistant-message-long = at most { $max } characters
kernel-site-assistant-too-many-messages = A conversation has at most { $max } messages. Start again with a new one.
kernel-site-assistant-day-used-up = You have used what the assistant may spend for one person in a day. It is available again tomorrow (UTC).
kernel-site-assistant-no-answer = The model gave no answer.
kernel-site-assistant-limit-calls = The model was stopped: it took more turns than one answer may have. The plan may be incomplete.
kernel-site-assistant-limit-tokens = The model was stopped: the answer used all it may spend. The plan may be incomplete.
kernel-site-assistant-limit-time = The model was stopped: the answer took too long. The plan may be incomplete.
kernel-site-assistant-model-failed = The language model could not be reached or gave no usable answer. The plan is as it was. Try again later.
kernel-site-assistant-model-changed = The site now uses another language model than the one this conversation was with, so a new conversation was begun. What was said and planned before is not sent to it.
kernel-site-assistant-step-type-create = Create the content type “{ $label }” ({ $name })
kernel-site-assistant-step-type-add-field = Add the field “{ $label }” ({ $name }) to the content type { $type }
kernel-site-assistant-step-type-change-field = Change how the field { $field } of the content type { $type } is presented
kernel-site-assistant-step-type-remove-field = Remove the field { $field } from the content type { $type }, with everything written in it
kernel-site-assistant-step-term-create-set = Create the term set “{ $label }” ({ $name })
kernel-site-assistant-step-listing-update = Change the listing { $name }
kernel-site-assistant-step-listing-delete = Delete the listing { $name }
kernel-site-assistant-step-menu-create = Create the menu “{ $label }” ({ $menu })
kernel-site-assistant-step-menu-rename = Call the menu { $menu } “{ $label }”
kernel-site-assistant-destroys-values = { $items ->
    [0] This destroys the field. No item holds a value of it now.
    [one] This destroys content: one item loses what is written in this field. It cannot be undone here.
   *[other] This destroys content: { $items } items lose what is written in this field, each translation counted. It cannot be undone here.
}
kernel-site-assistant-destroys-listing = This deletes the listing and its page. What it lists stays.
kernel-site-assistant-destroys = This destroys something.
kernel-site-assistant-destroys-later = a step that destroys something cannot stand after one that changes the same type, its items or the same listing: put it before that step, or in a plan of its own
kernel-site-assistant-confirm-step = Step { $number } destroys something: confirm it by itself. Nothing was carried out.
kernel-site-assistant-no-such-value = Only a text, a number, or a yes or no that the step has can be changed, into another of its kind.
kernel-site-assistant-step-long = the values of a step have at most { $max } bytes together
kernel-site-assistant-step-listing-create = Create the listing “{ $label }”
kernel-site-assistant-step-listing-create-page = Create the listing “{ $label }”, with a page at { $path }
kernel-site-assistant-step-content-create = Create an item of type { $type }: “{ $title }”
kernel-site-assistant-step-content-update = Change item { $id } of type { $type }
kernel-site-assistant-step-content-publish = Publish item { $id } of type { $type }
kernel-site-assistant-step-term-create = Create the term “{ $title }” in { $type }
kernel-site-assistant-step-term-update = Change term { $id } in { $type }
kernel-site-assistant-step-menu-add = Add the link “{ $title }” to the menu { $menu }
kernel-site-assistant-step-menu-update = Change link { $id } of the menu { $menu }
kernel-site-assistant-step-other = Run { $tool }
kernel-site-assistant-no-right-on-new-type = only an administrator can go on to fill the new type { $type }: nobody has a right on its items yet
kernel-backup-start-admin = Only an administrator may start a backup.
kernel-jobs-never-paused = The queue { $queue } cannot be paused: it holds what must not wait, such as password resets and what plugins are told of deletions.
kernel-jobs-no-such-queue = There is no queue { $queue }.
kernel-jobs-nothing-waits = Nothing in the queue { $queue } may wait, so there is nothing to pause.
