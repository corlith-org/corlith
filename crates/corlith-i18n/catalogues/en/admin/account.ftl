### The signed-in account's own pages: confirming it is you, and API tokens.

## Confirming it is you.
admin-account-your-password = Your current password
admin-account-on = On
admin-account-off = Off
admin-step-up-title = Confirm it is you
admin-step-up-confirm = Confirm
admin-step-up-then = { $message } Then make the change again.
admin-step-up-goes-on = { $message } Then what you began goes on by itself.
admin-step-up-code = Code from your authenticator app
admin-step-up-code-description = Only if you use two-step sign-in: a current code, or one of your recovery codes.

## API tokens.
admin-account-state-active = active
admin-account-state-expired = expired
admin-account-state-revoked = revoked
admin-account-make-token = Make a token
admin-account-name = Name
admin-account-name-description = What the token is for, such as the program that uses it.
admin-account-days = Expires after (days)
admin-account-days-description = Every token expires: from 1 to { NUMBER($max, useGrouping: "false") } days ({ NUMBER($default, useGrouping: "false") } when left empty).
admin-account-scope-legend = What the token may do
admin-account-scope-some = Only some of my permissions
admin-account-scope-description = Without this, the token may do everything your account may do. Either way it never does more than your account may at the time.
admin-account-scope-list = Permissions of the token
admin-account-password-description = A token acts as you: confirm it is you.
admin-account-make = Make token
admin-account-made-title = Token “{ $name }” made
admin-account-made-message = Copy it now: it is shown only this once. Anyone who has it can act as you until it expires or you revoke it.
admin-account-new-token = The new token
admin-account-copied = Copied
admin-account-copy = Copy
admin-account-tokens-title = API tokens
admin-account-tokens-description = Tokens let programs use the web API as you. Each is shown once, when it is made.
admin-account-api-off-title = The web API is turned off
admin-account-api-off-before = This site does not answer the API at the moment (
admin-account-api-off-after = ); tokens made here work once it is turned on.
admin-account-cannot-create = Your account may not make API tokens.
admin-account-your-tokens = Your tokens
admin-account-no-tokens = You have no tokens.
admin-account-token = Token
admin-account-may-do = May do
admin-account-everything = Everything you may do
admin-account-state = State
admin-account-expires = Expires
admin-account-last-used = Last used
admin-account-never = Never
admin-account-revoke = Revoke
admin-account-revoke-label = Revoke the token { $name }
admin-account-revoke-title = Revoke the token “{ $name }”?
admin-account-revoke-message = Programs using it stop working at once. This cannot be undone.
