### The plugin administration: the plugin list, its dialogs, publisher keys, plugin settings and
### the documents plugins supply (a plugin's own text is shown as given, never translated here).

admin-plugins-title = Plugins
admin-plugins-description = Plugins add to your site what it cannot do by itself, and each may do only what you allow it.
admin-plugins-empty = No plugins are installed.
admin-plugins-all = All plugins
admin-plugins-version = Version { $version }
admin-plugins-open-short = Open
admin-plugins-details = Details
admin-plugins-details-aria = Details of { $name }
admin-plugins-search = Find a plugin
admin-plugins-found = { $count ->
    [0] No plugin fits
    [one] { $count } plugin
   *[other] { $count } plugins
}
admin-plugins-waiting = Waiting for you
admin-plugins-installed-list = Installed
admin-plugins-need-held = Held: { $why }
admin-plugins-need-review = It changed what it asks for, and stays off until you review it.
admin-plugins-need-update = Update { $version } waits for your review.
admin-plugins-need-setting = It needs “{ $title }” in its settings.
admin-plugins-need-suspended = It failed repeatedly and is paused for a while.
admin-plugins-need-not-running = It is enabled but could not be started. The site log has the reason.
admin-plugins-failed = That did not work

## The upload form.
admin-plugins-install-heading = Install a plugin from a file
admin-plugins-package-label = Plugin package
admin-plugins-package-help = A .tar.gz package containing plugin.toml, plugin.wasm and its signature, at most { $limit }.
admin-plugins-upload = Upload

## Notices above the list.
admin-plugins-ledger-pending-title = The publisher ledger key waits for your decision
admin-plugins-ledger-pending-1 = The ledger has entries beyond the head last exported outside the database, so the new
admin-plugins-ledger-pending-2 = was not adopted and the plugins that depend on the ledger are held. An operator reviews those entries and decides on each with
admin-plugins-ledger-problem-title = The record of trusted publishers cannot be trusted
admin-plugins-ledger-problem-body = Somebody may have changed it in the database, so plugins that depend on it are held. Find out who could write to the database, and restore the database and the key from a backup if you can.
admin-plugins-ledger-open-title = Protect the record of trusted publishers
admin-plugins-ledger-open-why = The site remembers which publisher it trusts for each plugin; today, somebody who can write to its database could change that without being noticed.
admin-plugins-ledger-open-do = To prevent it, run “{ $command }” on the server and put what it prints into the settings as “{ $setting }”.
admin-plugins-unsigned-title = Unsigned packages are allowed
admin-plugins-unsigned-body = This site accepts unsigned and untrusted plugin packages. Use this only for development.

## Requirements of a plugin.
admin-plugins-requirement-met = met
admin-plugins-requirement-missing = not installed
admin-plugins-requirement-out-of-range = { $version } installed, out of range
admin-plugins-requirement-not-enabled = { $version } installed, not enabled

## Installed versions.
admin-plugins-versions = Installed versions
admin-plugins-active = Active
admin-plugins-rollback = Roll back
admin-plugins-activate = Activate
admin-plugins-rollback-aria = Roll back { $name } to { $version }
admin-plugins-activate-aria = Activate { $name } { $version }
admin-plugins-rollback-title = Roll back { $name } { $version }?
admin-plugins-activate-title = Activate { $name } { $version }?
admin-plugins-removes-list = This change removes these restrictions: { $items }.
admin-plugins-removes-confirm = This change removes these restrictions: { $items }. { $name } stops applying them.
admin-plugins-versions-help = A version that would get back capabilities you no longer grant, or that adds hooks, routes or permissions, needs your review again before it runs.

## A staged update.
admin-plugins-update-aria = { $name } { $version } update
admin-plugins-update-waits = Update { $version } waits for review
admin-plugins-update-keeps-running = { $name } { $version } keeps running until you approve or discard this update.
admin-plugins-update-other-key = It is signed by a different key than the running version.
admin-plugins-soak-title = Waiting to soak
admin-plugins-soak-1 = Waiting to soak until
admin-plugins-soak-2 = : the site only activates a release on its own once it is old enough, and then only if nothing else needs your review. You can approve it earlier.
admin-plugins-rolled-back-title = Rolled back automatically
admin-plugins-rolled-back = Rolled back automatically: { $reason }
admin-plugins-review-update = Review update
admin-plugins-discard-update = Discard update
admin-plugins-discard-aria = Discard the { $name } { $version } update
admin-plugins-discard-title = Discard { $name } { $version }?
admin-plugins-discard-message = The update is removed; { $name } { $version } keeps running.
admin-plugins-approve-update = Approve update
admin-plugins-update-title = Update { $name } to { $version }?

## A plugin's card.
admin-plugins-uninstall-message = The plugin and the data it stored are removed. This cannot be undone.
admin-plugins-meta = · by { $author } · interface { $version }
admin-plugins-disable-first = Disable these enabled plugins first:
admin-plugins-suspended-title = Suspended
admin-plugins-suspended-body = This plugin failed repeatedly and was paused; it is retried after a cool-down. The site log has the reason.
admin-plugins-review-required-title = Review required
admin-plugins-review-required-body = This plugin changed what it asks for since it was last enabled. It stays off until you review and grant its capabilities again.
admin-plugins-held-title = Held — still denying
admin-plugins-held-body = It is not running, but its restrictions keep denying in its place until an administrator enables, disables or uninstalls it.
admin-plugins-recover-open = Recover an earlier version
admin-plugins-not-running-title = Not running
admin-plugins-not-running-body = This plugin is enabled but could not be started on this server. The site log has the reason.
admin-plugins-deprecated = Deprecated
admin-plugins-capabilities = Capabilities
admin-plugins-capabilities-fold = { $count ->
    [one] May do { $count } thing{ $sensitive ->
        [0] {""}
       *[other] , which is sensitive
    }
   *[other] May do { $count } things, { $sensitive ->
        [0] none
       *[other] { $sensitive }
    } of them sensitive
}
admin-plugins-granted = (granted)
admin-plugins-not-granted = (not granted)
admin-plugins-requires = Requires
admin-plugins-storage = Stored data: { NUMBER($keys, useGrouping: "false") } of { NUMBER($maxKeys, useGrouping: "false") } keys, { $bytes } of { $maxBytes }
admin-plugins-required-by = Required by enabled plugins:
admin-plugins-pages-aria = { $name } pages
admin-plugins-locked = Only administrators can disable, uninstall or change the settings of a plugin that restricts access.
admin-plugins-open = Open { $label }
admin-plugins-started-title = { $name } is running
admin-plugins-started-page = Go on with “Open { $label }”: that is where you set it up and use it.
admin-plugins-started-settings = It has no page of its own. What you can set stands below.
admin-plugins-started-nothing = It has no page of its own and nothing to set: it works from now on.
admin-plugins-disable = Disable
admin-plugins-enable-aria = Enable { $name }
admin-plugins-enable = Enable
admin-plugins-review-enable = Review and enable
admin-plugins-uninstall = Uninstall
admin-plugins-uninstall-aria = Uninstall { $name }
admin-plugins-uninstall-title = Uninstall { $name }?
admin-plugins-disable-title = Disable { $name }?

## Trust and status labels.
admin-plugins-trust-trusted = Signed by a trusted key
admin-plugins-trust-untrusted-key = Signed by an unknown key
admin-plugins-trust-unsigned = Unsigned
admin-plugins-trust-modified = Locally modified
admin-plugins-trust-modified-title = Installed files were modified
admin-plugins-trust-modified-body = This plugin's files changed on the server after they were installed and verified, so they no longer match what was signed. They will not run. Install a fresh copy of the package.
admin-plugins-trust-unsigned-title = This package is not signed
admin-plugins-trust-untrusted-title = This package's signing key is not trusted
admin-plugins-trust-warning-body = Nobody this site trusts vouches for its code. Enable it only if you know where it came from and have reviewed it.
admin-plugins-status-installed = Installed
admin-plugins-status-enabled = Enabled
admin-plugins-status-disabled = Disabled
admin-plugins-status-needs-review = Needs review
admin-plugins-security-critical = Security-critical
admin-plugins-security-critical-title = Security-critical plugin
admin-plugins-security-critical-body = It restricts who may access, list, save or delete site data. Once enabled, disabling or uninstalling it lifts those restrictions, so that asks you to confirm each one.

## Confirmation dialogs.
admin-plugins-password-label = Your current password
admin-plugins-reason-label = Reason
admin-plugins-lifts-title = This lifts security restrictions
admin-plugins-lifts-default = This plugin is security-critical: its restrictions stop applying.
admin-plugins-lifts-legend = These restrictions stop applying:
admin-plugins-removal-version = This is version
admin-plugins-removal-digest = (consent digest
admin-plugins-removal-bound = : if the plugin changes before you confirm, the request is refused.
admin-plugins-tick-confirm = Tick each one to confirm. All are required.
admin-plugins-removal-password-help = Removing a restriction takes the same authority as adding one; confirm it is you.
admin-plugins-removed-title = This change removes security restrictions
admin-plugins-removed-label = This change removes these restrictions:
admin-plugins-removed-note = The plugin that enforced them will no longer apply them once this goes ahead.
admin-plugins-review-hooks = Hooks
admin-plugins-review-read-only = (read only)
admin-plugins-review-refused = Refused: { $problem }
admin-plugins-review-pages = Pages
admin-plugins-review-holders = for holders of
admin-plugins-review-anyone = for anyone
admin-plugins-review-webhook = for other services (a webhook)
admin-plugins-review-declarations = What it keeps, runs and offers
admin-plugins-review-permissions = Permissions
admin-plugins-review-restricted = (restricted)
admin-plugins-review-settings = Required settings
admin-plugins-review-setting-set = (set)
admin-plugins-review-setting-unset = (not set: it will not start)
admin-plugins-review-no-sbom = The package carries no software bill of materials.
admin-plugins-review-sbom = Software bill of materials: { NUMBER($count, useGrouping: "false") } components.
admin-plugins-review-digest = Consent digest
admin-plugins-review-digest-package = (the package and its signer; manifest
admin-plugins-enable-title = Enable { $name }?
admin-plugins-enable-plugin = Enable plugin
admin-plugins-why-review = Why this needs review
admin-plugins-key-changed-title = The publisher's signing key changed
admin-plugins-key-changed-body = This version is signed by a different key than the version it replaced, so it inherited nothing. Make sure the new key really belongs to the same publisher.
admin-plugins-key-previous = Previous key
admin-plugins-key-new = New key
admin-plugins-key-unsigned = unsigned
admin-plugins-acknowledge-legend = Restrictions this change removes:
admin-plugins-acknowledge-help = Tick each one to acknowledge it. All are required.
admin-plugins-no-capabilities = This plugin requests no capabilities: it can only respond to the hooks and routes it declares.
admin-plugins-asks-legend = This plugin asks to:
admin-plugins-asks-help = Tick each box to allow it. All are needed to enable the plugin.
admin-plugins-consent-subject = Version { $version } · by { $author } ·
admin-plugins-weight-data = The site's content, and people
admin-plugins-weight-reach = Outside the site, and in its name
admin-plugins-weight-own = Its own work
admin-plugins-own-work = { $count ->
    [one] Allow this, which works only with what is the plugin's own
   *[other] Allow these { $count }, which work only with what is the plugin's own
}
admin-plugins-missing = To go on, { $what }.
admin-plugins-missing-and = and
admin-plugins-missing-ticks = { $count ->
    [one] tick the box that is left
   *[other] tick the { $count } boxes that are left
}
admin-plugins-missing-password = enter your password
admin-plugins-review-notable = Know this too
admin-plugins-review-needs-setting = It does not start until “{ $title }” is filled in, in its settings.
admin-plugins-review-all = Everything it declares
admin-plugins-review-all-help = Folded, because the boxes and notes above already say what it may reach. Your consent covers all of it, and a later version that declares more waits for your review.
admin-plugins-review-pages-open = { $open ->
    [one] { $open } address open to everyone, under { $places }; { $inside } more only for people with a permission
   *[other] { $open } addresses open to everyone, under { $places }; { $inside } more only for people with a permission
}
admin-plugins-review-pages-inside = { $inside ->
    [one] { $inside } address, only for people with a permission; none is open to everyone
   *[other] { $inside } addresses, only for people with a permission; none is open to everyone
}
admin-plugins-review-keeps = { $kinds ->
    [one] Keeps { $kinds } kind of records of its own, { $personal } that may be about people; and what it runs and offers
   *[other] Keeps { $kinds } kinds of records of its own, { $personal } that may be about people; and what it runs and offers
}
admin-plugins-review-keeps-nothing = { $count ->
    [one] Keeps no records; { $count } note on what it runs and offers
   *[other] Keeps no records; { $count } notes on what it runs and offers
}
admin-plugins-review-hooks-sum = { $count ->
    [one] Is told of { $count } kind of event; if it can change the site by that, it says so above
   *[other] Is told of { $count } kinds of events; where it can change the site by that, it says so above
}
admin-plugins-review-permissions-sum = { $count ->
    [one] Brings { $count } permission, which only administrators have until you give it to a role
   *[other] Brings { $count } permissions, which only administrators have until you give them to a role
}
admin-plugins-review-settings-sum = { $count ->
    [one] Needs { $count } setting; if it is still empty, it is named above
   *[other] Needs { $count } settings; those still empty are named above
}
admin-plugins-sensitive = Sensitive
admin-plugins-consent-password-help = Granting capabilities gives this plugin authority on the site; confirm it is you.

## Recovering a version held for a revoked key.
admin-plugins-recover-title = Recover { $name }
admin-plugins-recover-confirm = Recover this version
admin-plugins-recover-warning-title = This runs a version signed by a revoked key
admin-plugins-recover-warning-body = Its key was revoked, so this site refuses it. Recovering it is your decision for exactly this version, named by the contents digest below; nothing else that key signed runs. The decision is recorded in the audit log.
admin-plugins-recover-choose = Choose the version to run again:
admin-plugins-recover-current = (the version held now)
admin-plugins-recover-digest = · contents digest
admin-plugins-recover-restrictions-none = Restrictions: none
admin-plugins-recover-restrictions = Restrictions: { $list }
admin-plugins-recover-accept-legend = Restrictions running { $version } removes:
admin-plugins-recover-accept-help = Tick each one to accept it. All are required.
admin-plugins-recover-reason-help = Recorded in the audit log.
admin-plugins-recover-password-help = Recovering a version changes what runs on the site; confirm it is you.

## Publisher keys.
admin-plugins-keys-heading = Publisher keys
admin-plugins-keys-description = Packages signed by a trusted key install as trusted. A revoked key is refused for good: nothing it signed installs or runs.
admin-plugins-keys-fold = { $count ->
    [0] No key yet. For the rare case that a key must be revoked
    [one] { $count } key. For the rare case that a key must be revoked
   *[other] { $count } keys. For the rare case that a key must be revoked
}
admin-plugins-keys-empty = No publisher keys are trusted or revoked.
admin-plugins-key-revoked = Revoked
admin-plugins-key-trusted = Trusted
admin-plugins-key-not-trusted = Not trusted
admin-plugins-key-revoke = Revoke
admin-plugins-key-revoke-aria = Revoke key { $fingerprint }
admin-plugins-key-scope-any = Trusted for any plugin.
admin-plugins-key-scope = Trusted for plugins: { $scope }.
admin-plugins-key-revoked-reason = Revoked: { $reason }
admin-plugins-key-revoke-any = Revoke a key
admin-plugins-key-hex-label = Key to revoke
admin-plugins-key-hex-help = The publisher's public key: 64 hexadecimal digits. It need not be listed above.
admin-plugins-key-hex-invalid = Enter 64 hexadecimal digits.
admin-plugins-key-revoke-this = Revoke this key
admin-plugins-revoke-title = Revoke this publisher key?
admin-plugins-revoke-confirm = Revoke permanently
admin-plugins-revoke-warning-title = This cannot be undone
admin-plugins-revoke-1 = Nothing this key signed installs or runs on this site again.
admin-plugins-revoke-2 = Every plugin it signed stops now.
admin-plugins-revoke-3 = Security-critical plugins it signed are held: their restrictions keep denying until you disable or uninstall them.
admin-plugins-revoke-key-label = Publisher key
admin-plugins-revoke-reason-help = Recorded in the audit log and shown beside the key.
admin-plugins-revoke-password-help = Revoking a key stops plugins site-wide; confirm it is you.

## A plugin's settings.
admin-plugins-settings-aria = { $name } settings
admin-plugins-settings-locked = Only administrators can change the settings of a plugin that restricts access.
admin-plugins-settings-password-help = This plugin restricts access; its settings can lift that, so saving them needs your password.
admin-plugins-settings-save = Save settings
admin-plugins-settings-fold = Settings ({ $count }): they can wait until it is enabled
admin-plugins-settings-more = { $count ->
    [one] { $count } more setting
   *[other] { $count } more settings
}

## A page a plugin supplies.
admin-plugins-page-description = Provided by the { $name } plugin.
admin-plugins-page-origin-title = Third-party content
admin-plugins-page-origin-body = Everything below comes from the { $name } plugin, not from this site. Never enter a password or other secret here.
admin-plugins-page-aria = Content from the { $name } plugin

## The documents plugins supply.
admin-plugins-ui-table = Table
admin-plugins-ui-no-rows = No rows.
admin-plugins-ui-form-blocked-notice = A form was blocked because it does not submit to this plugin.
admin-plugins-ui-form-blocked-title = Form blocked
admin-plugins-ui-form-blocked-body = This plugin form asks for a password or another secret. Plugin pages may not ask for credentials, so it was not shown.
admin-plugins-ui-select = - Select -
admin-plugins-ui-submit = Submit
admin-plugins-ui-unsupported = This plugin page uses a document format this site cannot display.

## What plugins do to the whole site.
admin-plugin-site-title = What plugins do to the site
admin-plugin-site-help = What plugins close, and their short links. You always see the whole site; no plugin can close the administration or sign-in.
admin-plugin-site-plugin = Plugin
admin-plugin-site-closed = Closed parts
admin-plugin-site-none-closed = Nothing is closed.
admin-plugin-site-held = { $plugin } does not run, and what it closed stays closed
admin-plugin-site-held-help = Visitors see it again only once you decide: on the plugin’s page, let another version run, or switch the plugin off or remove it.
admin-plugin-site-what = Closed
admin-plugin-site-when = From – until
admin-plugin-site-who = Who passes
admin-plugin-site-links = Private links
admin-plugin-site-everything = The whole site
admin-plugin-site-path = { $path } and below
admin-plugin-site-subtype = content of type { $subtype }
admin-plugin-site-item = item { $item }
admin-plugin-site-administrators = whoever may open the administration
admin-plugin-site-role = role { $role }
admin-plugin-site-password = whoever knows the password
admin-plugin-site-link = whoever has a private link
admin-plugin-site-except = except { $what }
admin-plugin-site-start = the start page
admin-plugin-site-not-found = visitors are told there is nothing
admin-plugin-site-stay = who then stays let in for { $days ->
    [one] { $days } day
   *[other] { $days } days
}
admin-plugin-site-stay-browser = who then stays let in until the browser closes, a day at most
admin-plugin-site-kept-out = never role { $role }
admin-plugin-site-unknown-roles = { $plugin }, rule { $rule }: this site has no role { $roles }
admin-plugin-site-unknown-roles-help = The role may be mistyped, renamed or removed. It keeps nobody out and lets nobody in. Correct it where the plugin makes its rules.
admin-plugin-site-links-of = Private links for { $rule }
admin-plugin-site-days = Valid for days
admin-plugin-site-make = Make a link
admin-plugin-site-end = End all links
admin-plugin-site-end-ask = Every private link made so far for this rule stops working at once, also for those who already used one.
admin-plugin-site-made = Private link
admin-plugin-site-once = Whoever opens this address may see what is closed. It is shown only this once.
admin-plugin-site-short = Short links
admin-plugin-site-none = None.
admin-plugin-site-from = From
admin-plugin-site-to = To
admin-plugin-site-status = Status
