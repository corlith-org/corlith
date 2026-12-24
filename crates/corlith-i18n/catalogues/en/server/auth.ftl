### Problems with accounts, passwords, roles and sign-in codes, shown next to the form field.

auth-already-taken = is already taken
auth-already-in-use = is already in use
auth-email-invalid = must be a valid email address
auth-email-not-normalized = must be written in its plain form (no full-width letters, ligatures or similar characters)
auth-username-length = must be { $min } to { $max } characters
auth-username-characters = may contain only letters, digits, dots, underscores and hyphens
auth-username-reserved = may not start with `{ $prefix }` (reserved for unconfirmed sign-ups)
auth-status-invalid = `{ $value }` is not a status
auth-password-too-short = must be at least { $min } characters
auth-password-too-long = must be at most { NUMBER($max, useGrouping: "false") } characters
auth-password-same-username = must not be the same as your username
auth-password-same-email = must not be the same as your email address
auth-roles-implicit = `{ $role }` is assigned implicitly
auth-roles-missing = `{ $role }` does not exist
auth-role-name-invalid = must start with a lowercase letter and contain only lowercase letters, digits and underscores
auth-role-label-length = must be 1 to { $max } characters
auth-role-builtin-admin = cannot be changed on a built-in role
auth-role-unknown-permission = `{ $permission }` is not a declared permission
auth-role-admin-implicit = administrator roles hold every permission implicitly
auth-two-step-anonymous = visitors who are not signed in cannot be asked for two-step sign-in

### Sign-in links and codes.

auth-token-invalid = is invalid or has expired
auth-sign-in-link-inactive = Only an active account with a confirmed address can be given a sign-in link.
auth-sign-in-link-two-step = This account uses two-step sign-in, or must. A sign-in link skips the second step: issue it for recovery (`--recovery`), which the audit log records.
auth-token-busy = is being used by another request; try again in a moment
auth-token-throttled = has been tried too many times; wait a while and try again
auth-code-invalid = This code is not valid.
auth-code-locked = Too many wrong codes were entered for this account today. Sign in with one of your recovery codes, or try again tomorrow.
auth-code-no-setup = Start again: no new authenticator is being set up in this browser.

### Permissions this module declares.

auth-permission-user-administer = Administer users
auth-permission-user-administer-description = Create, edit, block and delete user accounts, set their passwords and addresses, and assign roles — limited to accounts and roles whose permissions the holder has and that carry no restricted permission.
auth-permission-user-view = View user accounts
auth-permission-role-administer = Administer roles and permissions
auth-permission-role-administer-description = Create, change and delete roles and change which permissions each role holds — limited to permissions the holder has and that are not restricted.
auth-permission-admin-access = Use the administration interface
auth-permission-two-step-reset = Reset another account's two-step sign-in
auth-permission-two-step-reset-description = Remove another account's authenticator and recovery codes, so that it can sign in with its password alone (and set up a new authenticator) — limited to accounts whose roles the holder could assign.
