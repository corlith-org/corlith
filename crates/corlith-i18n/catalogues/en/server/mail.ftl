### Text the mail module shows to people and writes in mails.

### The account mails every site sends until it replaces them: subjects, and the sentences of the text and HTML bodies.

mail-greeting = Hello,
mail-verify-subject = Confirm your email address for { $site_name }
mail-verify-intro = Please confirm this email address to finish signing up for { $site_name } (you choose your username and password there):
mail-verify-link-label = Confirm my address
mail-verify-outro = The link works once and expires at { $expires_at }. If you did not sign up, ignore this message; no account is created without confirmation.
mail-already-subject = Sign-up attempt on { $site_name }
mail-already-intro = Someone tried to sign up for { $site_name } with this email address, which already has an account.
mail-already-text-sign-in = If it was you, sign in here:
mail-already-text-reset = Forgot your password? Choose a new one here:
mail-already-html-choice = If it was you, { $sign_in }, or { $reset }.
mail-already-sign-in-label = sign in
mail-already-reset-label = choose a new password
mail-already-ignore = If it was not you, you can ignore this message.
mail-reset-subject = Reset your { $site_name } password
mail-reset-text-intro = A new password was requested for your { $site_name } account. Choose one here:
mail-reset-html-intro = A new password was requested for your { $site_name } account.
mail-reset-link-label = Choose a new password
mail-reset-outro = The link works once and expires at { $expires_at }. If you did not ask for this, ignore this message; your password stays the same.
mail-address-subject = The email address of your { $site_name } account was changed
mail-address-intro = The email address of your { $site_name } account was just changed. Mail about the account no longer comes to this one.
mail-address-warning = If you did not ask for this, tell the people who run the site at once: whoever has the new address can reset your password.
mail-confirm-address-subject = Confirm this email address for { $site_name }
mail-confirm-address-intro = This email address was entered for an account on { $site_name }. To use it there, sign in to that account and open this link:
mail-confirm-address-link-label = Confirm this address
mail-confirm-address-outro = The link works once, only for that account, and expires at { $expires_at }. If you did not ask for this, ignore this message: nothing changes.
mail-address-in-use-subject = Your email address was entered on { $site_name }
mail-address-in-use-intro = Someone asked to use this email address for another account on { $site_name }. It already belongs to your account, and nothing was changed.
mail-address-in-use-ignore = If it was you, sign in to the account that has this address, or give the other one a different address. If it was not you, you can ignore this message.
mail-changed-subject = Your { $site_name } password was changed
mail-changed-intro = The password of your { $site_name } account was just changed.
mail-changed-text-warning = If this was not you, reset your password now and review your account:
mail-changed-html-warning = If this was not you, { $reset } and review your account.
mail-changed-reset-label = reset your password now
mail-enrol-subject = Your { $site_name } sign-in code
mail-enrol-intro = Your password was just used to sign in to { $site_name }, and your account must set up two-step sign-in. To confirm it is you, enter this code on the sign-in page:
mail-enrol-outro = It works once and expires at { $expires_at }. If you did not just sign in, someone knows your password: do not share this code, and change your password.
mail-two-step-subject = Two-step sign-in on { $site_name }
mail-two-step-text-warning = If this was not you, someone may know your password: reset it now and review your account:
mail-two-step-html-warning = If this was not you, someone may know your password: { $reset } and review your account.
mail-two-step-reset-label = reset it now

### What the site tells those who run it.

mail-backup-subject = The scheduled backup of { $site_name } failed
mail-backup-intro = { $site_name } could not make its scheduled backup, and tried more than once.
mail-backup-last = The last good backup was made on { $last_good }.
mail-backup-never = There is no good backup from the schedule yet.
mail-backup-look = The administration says why, as does the command corlith doctor on the server:
mail-backup-link-label = Open the administration
mail-requests-subject = Requests wait for your decision on { $site_name }
mail-requests-intro = On { $site_name }, programs have asked for changes that a person decides on. New requests you may decide: { $count }.
mail-requests-all = All that wait:
mail-requests-all-label = All that wait
mail-requests-sign-in = You sign in, look at what a request would do, and approve or refuse it there. Nothing happens by opening a link.

### Problems with an email address.

mail-address-control = the address contains a control or line-break character
mail-address-invalid = the address is not a valid email address
mail-address-name-control = the address name contains a control or line-break character
mail-address-name-deceptive = the address name contains an invisible formatting character or an encoded word
mail-address-name-long = the address name is too long
mail-address-empty-or-long = the address is empty or too long

### Problems with a message to send.

mail-recipients-none = at least one recipient is required
mail-recipients-many = at most { NUMBER($max, useGrouping: "false") } recipients
mail-recipients-limit = the message has more recipients than the global per-minute limit
mail-subject-length = must be 1 to { NUMBER($max, useGrouping: "false") } characters
mail-subject-control = must not contain control or line-break characters
mail-subject-deceptive = must not contain invisible formatting characters or encoded words
mail-body-required = a text or HTML body is required
mail-body-long = must be at most { NUMBER($max, useGrouping: "false") } bytes
mail-body-nul = must not contain NUL characters
mail-attachments-many = at most { NUMBER($max, useGrouping: "false") }
mail-attachment-name = a file name is empty, too long or unsafe
mail-attachment-type = a content type is invalid
mail-message-long = the message exceeds { NUMBER($max, useGrouping: "false") } bytes
mail-headers-many = at most { NUMBER($max, useGrouping: "false") }
mail-header-name = custom header names must be `X-` followed by letters, digits or `-`
mail-header-value = a header value is too long or contains a control or line-break character
mail-message-id = must look like { $format }
