### The plugin administration: the plugin list, its dialogs, publisher keys, plugin settings and
### the documents plugins supply (a plugin's own text is shown as given, never translated here).

admin-plugins-title = Plugins
admin-plugins-description = Sandboxed extensions. A plugin reaches site data only through the capabilities you grant, receives only the hooks its grant covers, and serves pages only under { $path } to holders of its permissions.
admin-plugins-empty = No plugins are installed.
admin-plugins-failed = That did not work

## The upload form.
admin-plugins-install-heading = Install a plugin
admin-plugins-package-label = Plugin package
admin-plugins-package-help = A .tar.gz package containing plugin.toml, plugin.wasm and its signature, at most { $limit }.
admin-plugins-upload = Upload

## Notices above the list.
admin-plugins-ledger-pending-title = The publisher ledger key waits for your decision
admin-plugins-ledger-pending-1 = The ledger has entries beyond the head last exported outside the database, so the new
admin-plugins-ledger-pending-2 = was not adopted and the plugins that depend on the ledger are held. An operator reviews those entries and decides on each with
admin-plugins-ledger-open-title = The publisher ledger is not authenticated
admin-plugins-ledger-open-1 = Nothing outside the database vouches for the record of which publisher keys are trusted for which plugins, so whoever can write to the database can inject a pin or an exemption. Set
admin-plugins-ledger-open-2 = in the settings (
admin-plugins-ledger-open-3 = makes one). If it is set and this still shows, the ledger was tampered with: affected plugins are held until an administrator reviews them.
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
admin-plugins-granted = (granted)
admin-plugins-not-granted = (not granted)
admin-plugins-requires = Requires
admin-plugins-storage = Stored data: { NUMBER($keys, useGrouping: "false") } of { NUMBER($maxKeys, useGrouping: "false") } keys, { $bytes } of { $maxBytes }
admin-plugins-required-by = Required by enabled plugins:
admin-plugins-pages-aria = { $name } pages
admin-plugins-locked = Only administrators can disable, uninstall or change the settings of a plugin that restricts access.
admin-plugins-disable = Disable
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
admin-plugins-review-hooks-heading = Hooks it receives
admin-plugins-review-read-only = (read only)
admin-plugins-review-refused = Refused: { $problem }
admin-plugins-review-pages = Pages
admin-plugins-review-pages-heading = Pages it serves
admin-plugins-review-holders = for holders of
admin-plugins-review-permissions = Permissions
admin-plugins-review-permissions-heading = Permissions it declares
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
admin-plugins-asks-help = Tick each capability to grant it. All are required to enable the plugin.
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
