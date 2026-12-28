### Sign-in, sign-up and password pages.

auth-email = Email
auth-password = Password
auth-username = Username
auth-code = Code
auth-continue = Continue
auth-cancel-start-over = Cancel and start over
auth-back-to-login = Back to log in
auth-send-link = Send the link

## Log in.
auth-login-title = Log in
auth-login-identifier = Username or email
auth-create-account = Create an account

## Forgot your password.
auth-forgot-title = Forgot your password?
auth-forgot-description = Enter the email address of your account and we will mail you a link to choose a new password.

## Sign up.
auth-register-description = We will mail a link to confirm your address; there you choose your username and password.
auth-updates = Email me product updates and security updates

## The page a mailed link leads to.
auth-reset-title = Choose a new password
auth-reset-submit = Change password
auth-verify-title = Choose your username and password
auth-verify-submit = Confirm and set password
auth-new-password = New password
auth-repeat-password = Repeat the password
auth-link-unusable-title = This link cannot be used
auth-link-unusable = The link is invalid or has expired.
auth-link-new = Ask for a new one
# Must be the same as auth-token-invalid of the server's messages: the page knows it by this.
auth-link-invalid = is invalid or has expired
auth-link-not-now-title = Not right now
auth-link-not-now = This link { $reason }.

## The address of one's own account.
auth-address-title = Your email address
auth-address-confirmed = confirmed
auth-address-unconfirmed = not confirmed
auth-address-waiting-title = Waiting for the link to be opened
auth-address-waiting = We were asked to confirm { $address }. Open the link in our message there while you are signed in here. If no message arrives, check the address and ask again.
auth-address-waiting-until = The link works until
auth-address-confirm-heading = Confirm this address
auth-address-confirm-description = We will mail a link to { $address }. Until the address is confirmed, we cannot send a link there to choose a new password.
auth-address-confirm-submit = Send me the link
auth-address-change-heading = Change your address
auth-address-change-description = We will mail a link to the new address. The address you have stays in use until you open that link. You are then signed out everywhere else, and your API tokens end.
auth-address-new = New email address
auth-address-password-description = Confirm it is you.
auth-address-updates-heading = Update emails
auth-address-updates-since = You asked for them on
auth-address-updates-unconfirmed = Confirm your address first.
auth-address-updates-submit = Save
auth-address-link-title = Confirm your email address
auth-address-link-description = Confirm that you can read mail at this address, and use it for your account.
auth-address-link-submit = Confirm the address
auth-address-link-other-account = It works once, and only for the account that asked for it.
auth-address-sign-in-title = Sign in first
auth-address-sign-in = Sign in to the account you want to use this address for, then open the link in the message again.

## A one-time sign-in link from the site's operator.
auth-signin-link-title = Sign in with a link
auth-signin-link-description = This link signs you in once, without your password.
auth-signin-link-submit = Sign in
auth-signin-link-password = Log in with your password.

## The second step of signing in.
auth-twostep-title = Two-step sign-in
auth-twostep-description = Your password was right. One more step to sign in.
auth-twostep-code-description = The six-digit code from your authenticator app, or one of your recovery codes.
auth-twostep-codes-title = Two-step sign-in is on
auth-twostep-codes-description = You are signed in.

## Setting up the second step at sign-in.
auth-setup-title = Set up two-step sign-in
auth-setup-required = This site requires two-step sign-in for your account. Set up an authenticator app to finish signing in.
auth-setup-proof = Confirm it is you
auth-setup-enrolment-code = Enrolment code
auth-setup-mailed = We sent a code to your email address. It works once, for 15 minutes. If you asked more than once, use the code of the latest message.
auth-setup-ask-admin = Ask an administrator of this site for an enrolment code. It works once.
auth-setup-submit = Turn on and sign in

## Setting up an authenticator (also on the security page).
auth-enrol-label = Set up an authenticator
auth-enrol-pending-title = A new authenticator is being set up
auth-enrol-pending = Its key was shown once, when the setup started. If you added it to your app, enter the code the app shows now. Otherwise start again.
auth-enrol-scan = Open an authenticator app on your phone or computer and add an account by scanning this code.
auth-enrol-manual = Cannot scan it? Enter this key by hand for { $issuer } ({ $account }):
auth-enrol-key = Setup key
auth-enrol-once = The key is shown only this once.
auth-enrol-confirm = Confirm the authenticator
auth-enrol-code-description = Enter the six-digit code the app shows now.
auth-enrol-password = Your current password
auth-enrol-password-description = Confirm it is you before the new authenticator is turned on.

## The sign-in security of an account: in the administration, and on the site for everybody.
auth-second-step-label = Code from your authenticator app
auth-second-step-description = Or one of your recovery codes.
auth-security-your-password = Your current password
auth-security-title = Sign-in security
auth-security-description = Two-step sign-in asks for a code from an authenticator app as well as your password.
auth-security-two-step = Two-step sign-in
auth-security-status = Status:
auth-security-on = On
auth-security-off = Off
auth-security-set-up = Authenticator set up
auth-security-codes-left = . Recovery codes left: { NUMBER($count, useGrouping: "false") }.
auth-security-required-title = Required by your role
auth-security-required-message = One of your roles requires two-step sign-in, so you cannot do without it: you can replace your authenticator, not remove it.
auth-security-replace-heading = Replace the authenticator
auth-security-setup-heading = Set up an authenticator
auth-security-begin-description = Confirm it is you before a new authenticator is made. Any authenticator you have stays in force until the new one is confirmed.
auth-security-replace = Replace authenticator
auth-security-setup = Set up authenticator
auth-security-turn-on = Turn on
auth-security-cancel-setup = Cancel setup
auth-security-codes-heading = Make new recovery codes
auth-security-codes-description = The codes you have now stop working.
auth-security-codes-submit = Make new codes
auth-security-codes-confirm-title = Make new recovery codes?
auth-security-codes-confirm-message = The recovery codes you have now stop working at once.
auth-security-remove-heading = Remove the authenticator
auth-security-remove-description = Sign-in goes back to the password alone.
auth-security-remove = Remove authenticator
auth-security-remove-confirm-title = Remove the authenticator?
auth-security-remove-confirm-message = Signing in will need only your password, and your recovery codes stop working.
auth-sessions-title = Where you are signed in
auth-sessions-here = This browser is signed in.
auth-sessions-since = Signed in
auth-sessions-until = Runs out
auth-sessions-none = You are signed in nowhere else.
auth-sessions-more = You may be signed in in more places than are listed here. You can sign out of all of them at once.
auth-sessions-end-heading = Sign out elsewhere
auth-sessions-everywhere = Everywhere but in this browser. Your API tokens stop working too.
auth-sessions-end = Sign out there
auth-previews-title = Links to previews that you made
auth-previews-description = Whoever has a link sees its item without an account. A link ends when you change your password, when you sign out everywhere else, and when you or an administrator end the session it was made in. If you just sign out, it goes on working.
auth-previews-more = You have more links than are listed here. You can withdraw all of them at once.
auth-previews-item = Item
auth-previews-unseen = An item that you can no longer open
auth-previews-by-token = { $title }, with an API token
auth-previews-made = Made
auth-previews-until = Works until
auth-previews-opened = First opened
auth-previews-not-opened = Not yet
auth-previews-withdraw = Withdraw
auth-previews-withdraw-label = Withdraw the link to { $title }, made { $made }
auth-previews-withdraw-title = Withdraw this link?
auth-previews-withdraw-message = Whoever has it sees nothing any more.
auth-previews-withdraw-all = Withdraw all my links
auth-previews-withdraw-all-title = Withdraw all your links?
auth-previews-withdraw-all-message = Whoever has one sees nothing any more.

## The password of a page a plugin closed.
auth-pass-title = This page has a password
auth-pass-description = Enter the password you were given to go on.
auth-pass-password = Password of the page
auth-pass-continue = Continue
