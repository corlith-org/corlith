# corlith-auth

Identity and authorization: users, roles, permission grants, password hashing, principals,
and the self-service account flows (sign-up with email verification, password reset).

This file records the threat-model decisions, for maintainers and reviewers. The rustdoc
on `UserService::authenticate_detailed` and the `throttle` module carry the details.

## Storage

- **Backends.** Every service runs on Postgres, MySQL 8.4, MariaDB 11.4 and SQLite through
  `corlith_db::Db`, and the whole test suite runs on each (`cargo xtask test-db`). The
  constructors take `impl Into<Db>`, so a legacy Postgres `Pool` still works.
- **Schema.** `SCHEMA` is the schema in the `corlith_db::schema` DSL, applied with
  `Db::migrate`. `MIGRATIONS` is the same schema rendered for Postgres, for the legacy
  Postgres-only migrator, until the kernel switches (a unit test keeps them identical).
  Nothing has been released, so the old `0001`/`0002` SQL migrations were replaced rather
  than extended: drop existing development databases.
- **Case-insensitivity.** `username_folded` and `email_folded` hold the values lowercased
  in Rust (full Unicode). Uniqueness and lookups use them, so all backends agree. The
  unique constraints `users_username_key`, `users_email_key` and `roles_name_key` map to
  the same field errors everywhere. Roles have a named unique key instead of a primary key,
  because MariaDB cannot name a violated primary key.
- **Time.** Every timestamp, including throttling cutoffs and token expiry, is computed in
  Rust and bound, never read from the server's clock. "Never" expiries are clamped to
  the last storable instant (year 9999).
- **Transactions.** Anything that reads and then writes uses `Db::begin_write`, which is
  `BEGIN IMMEDIATE` on SQLite. Token redemption therefore serialises on SQLite's single
  writer, and on row locks elsewhere (`READ COMMITTED` on every server backend).

## Account enumeration

Nothing a public caller sees may depend on whether an account exists.

- **Login.** Unknown account, wrong password, blocked account and unconfirmed sign-up are
  one outcome (`LoginOutcome::Failed`; `Error::Unauthenticated` from `authenticate`). Each
  costs exactly one Argon2 computation: a real verification, or a dummy one when there is
  no account or no usable hash. Tests assert on the hashing counters (`HashingStats`), not
  on wall-clock time.
- **Sign-up and reset requests** answer `RequestOutcome::Accepted` for every well-formed
  address. The difference is only in which notice the address's owner receives
  (`AccountNotice`), and notifier failures are logged, never returned. Neither request
  hashes anything. The notifier must enqueue rather than send synchronously, because a
  slow send for known addresses would show in the response time. The database work still
  differs slightly between known and unknown addresses (a token insert), which is
  accepted.
- **The administrative path** (`UserService::create`, `update`) keeps precise
  "is already taken" field errors. Administrators may know which accounts exist. Never
  expose it to the public: public sign-up goes through `start_registration`.
- **Shape errors** (a malformed email or username, or a password-policy failure) are
  reported, because they depend only on the input.
- **Usernames.** A sign-up asks for an address, and may record whether the visitor asked
  for product and security update emails (default off; stored on the new pending account;
  a later request for the same address does not change it). The username is chosen with the
  password when the address is confirmed (`verify_email`), checked after the token. Whether a
  username is free therefore never depends on another address (seventh review X1: a sign-up
  that held the requested username only for unknown addresses told a second sign-up with
  the same username whether the first address had an account), and only a link's holder
  learns whether a username is taken. A pending account carries a placeholder
  (`pending_username`) until then. Nothing sends those update emails yet.
- **Confirming an account's address** (`start_address_confirmation`, `confirm_address`) writes a token
  whatever the address is, also when it is another account's, whose owner gets the notice then. The
  link is bound to the account, the address and the credential epoch.
- **The request methods are raw writers.** `start_registration`, `start_password_reset`,
  `start_address_confirmation`, `prune_links` and `prune_sign_ups` take the authority gate's witness: the application runs them through its
  gate, which audits what they write (seventh review X8).

## Throttling

- One mechanism (`throttle.rs`, table `login_attempts` with an `action` column) serves
  logins, sign-up requests and reset requests. Each has a per-key limit and a per-IP limit
  over a sliding window.
- **Keys.** Login failures count against the account when the identifier names one, so
  typing the username or the email address draws on the same allowance. When the
  identifier matches no account, failures count against the identifier, trimmed and
  lowercased. Keys longer than 255 characters are stored as their SHA-256. Requests count
  against the address as typed, lowercased.
- **Client addresses.** The per-IP limit counts an IPv4 address on its own, an
  IPv4-mapped IPv6 address as that IPv4 address, and an IPv6 address by its /64. A client
  therefore cannot escape the limit by rotating addresses inside its own network. The
  address itself must come from a trusted source; the HTTP layer decides that.
- **Networks** (ninth review Z4). Login failures also count against the client's network,
  an IPv4 /24 or an IPv6 /48 (`max_failures_per_network`, default 500 per window, never less
  than the per-IP limit): one /48 holds 65,536 /64s, and without this one network could keep
  password hashing busy for as long as it liked. A success or a "busy" answer is not a
  failure and is forgotten. There is deliberately **no global** login budget: once used
  up it would lock every user out, which is worse than the slow logins a distributed flood
  causes. Users who share a /24 or /48 with an attacker share its network budget.
- **Busy hashing.** When no hashing permit comes free in time, a login, a step-up and a
  token redemption all answer "busy, retry shortly" and forget their attempt: nothing was
  checked, so a flood that keeps hashing busy cannot use up a token's redemption budget or
  anyone's failure budget (eighth review Y7, ninth review Z4).
- **Fair share of hashing** (tenth review A1). Failure counts do not bound successes, so
  every computation names who it is for (`HashClaim`: client address, its network, the
  account) and each key holds at most a quarter of the permits at once and spends a
  per-minute budget (`FairShare`) that no outcome resets. A key over its budget gives way —
  answered busy at once — only when hashing is contended: an idle server refuses nobody, so
  a shared address or a proxy is never locked out by the budget alone.
- **Atomicity.** Each attempt is recorded first and counted second, including itself.
  The `i`-th committed attempt therefore sees at least `i` rows, and at most `limit`
  attempts are ever admitted. Concurrency can only over-refuse. This needs only INSERT,
  COUNT and DELETE with bound values, so it holds on every backend. Each statement
  commits on its own. Postgres and MySQL/MariaDB run at `READ COMMITTED`, so a count sees
  every committed insert. SQLite commits inserts one at a time through its single writer.
  The concurrency tests run on all four backends. Every timestamp is bound from Rust.
- **Refused attempts** delete their own row, so they never extend a lockout. They never
  check the password, so lockout never helps an attacker guess.

## Lockout

- `authenticate_detailed` reports `Throttled { retry_after }`, so the interface can say
  "too many attempts". Unknown identifiers are throttled exactly like accounts: same
  limit, same window, same delay. Revealing a lockout therefore reveals nothing about
  existence.
- **Residual signal.** An attacker who already holds both a username and an email can
  learn whether they belong to one account: exhaust the allowance with one, then try the
  other. This costs them the lockout and their per-IP budget.
- **Bounding abuse.** Anyone who knows a username can lock it out. The consequences are
  bounded:
  - The lockout lasts at most one window after the last counted failure.
  - The per-IP limit is the primary defence. One address can lock at most
    `max_failures_per_ip / max_failures_per_identifier` accounts per window.
  - A password reset clears the account's failures, so the owner always has a way back
    in.
- **Accepted trade-off.** An attacker with many addresses can keep one account locked.
  This is the price of refusing unbounded distributed guessing.

## Tokens

- **Format.** A token is `<uuid>.<64 hex>`. The id selects the row. The secret has 256
  bits of entropy, and only its SHA-256 is stored. The digests are compared in constant
  time.
- **Use.** Tokens are single-use: the redeeming transaction deletes the row and proceeds
  only if it deleted it. Concurrent redemptions therefore succeed at most once. Tokens
  expire, with a default lifetime of 24 hours for verification and 1 hour for a reset.
  Each user has at most one live token per purpose (a unique index). Issuing a token
  replaces the previous one under a row lock taken with a no-op `UPDATE`.
- **Failures.** Every unusable token gets the same `token` field error: malformed,
  unknown, wrong purpose, expired or used. A password that fails the policy, or a username
  that is malformed or taken, is reported without consuming the token.
- **Redemption cost** (seventh review X3). `prepare_verification` / `prepare_reset` count the
  attempt against a per-client and a per-token budget (`max_redemptions_per_ip`,
  `max_redemptions_per_token`) before anything else, refuse an unusable token before any
  hashing, and claim the token in the process, so only one redemption of a token hashes at
  a time (`TOKEN_BUSY` for the others); `PasswordHashing` runs at most `concurrency()`
  computations at once (twice the cores by default).
- **Choosing the password.** Sign-up takes no password. The password is chosen when the
  address is confirmed (`verify_email`), so a stranger who signs up with someone else's
  address cannot plant a password on that account. Unconfirmed accounts cannot log in.
  They are deleted, which frees the address, once their link has expired, and at the latest
  `pending_lifetime` (three days) after they were created however many fresh links they
  were sent (seventh review X4). Asking again for a pending address, in any spelling, sends a
  fresh link to the stored address only; nothing else about the pending account changes.
- **Ending sessions.** Any password change (a reset or `set_password`) voids outstanding
  reset tokens and bumps `users.credential_epoch`. A session resolved with
  `AccessService::principal_for_session(user_id, epoch)` stops being authenticated once
  the epoch moves on. `UserService::end_sessions` bumps it explicitly.

## Two-step sign-in

- **Codes.** `two_step.rs`: RFC 6238 (HMAC-SHA-1, six digits, 30 s, one step of skew) checked
  against the RFC vectors; the last accepted step is stored and moved by compare-and-swap, so a
  code is never accepted twice. Recovery codes (ten, 80 bits each) are stored as keyed digests
  and used up by a conditional update.
- **Secrets** are sealed (AES-256-GCM, account id as associated data) under a key derived from
  the application's `TwoStepKey`; the crate never stores or returns them in the clear after
  setup. A setup is confirmed only with a current code and the binding of the browser that
  started it, within ten minutes.
- **Attempts** at sign-in (`check_second_step`) use the login throttle's admission
  (`throttle::admit_client`: per account, per client address, per network) with an action of
  their own: a password success or reset clears only login failures. Unknown codes, used codes,
  wrong codes and accounts without an authenticator are one outcome.
- **Writers** (`start_two_step`, `confirm_two_step`, `cancel_two_step_setup`,
  `replace_recovery_codes`, `remove_two_step`, `end_sessions_without_two_step`,
  `RoleService::set_two_step_required`) take the gate's witness and move the credential epoch
  where what proves the account changes.

## Password hashing

- **Algorithm.** Argon2id v19 with injectable costs. Tests use the minimum cost.
- **Upgrades only.** A stored hash is rehashed on login only when it is weaker than the
  configuration in some respect: algorithm, version, memory, time, parallelism or output
  length. The new hash takes the larger value of each cost, so lowering the configured
  cost never downgrades stored passwords.
- **Concurrent changes.** The upgrade writes only if the stored hash is still the one
  that was verified, so a concurrent password change wins.
