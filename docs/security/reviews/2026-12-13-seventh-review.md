# Seventh-pass security review — 2026-12-13

**Scope.** Two parts, on branch `foundation` at `04c62f9`:

- **A.** The sixth review's fixes (commit `a5dac44`, diff `ca9f679..a5dac44`), findings W1–W10.
- **B.** The mail wiring and account self-service (commit `04c62f9`, diff `a5dac44..04c62f9`).

The new `crates/corlith-text` crate and uncommitted files were out of scope.

**Nature of the review.** Read-only, plus targeted test runs and temporary mutations. Each mutation was reverted afterwards; `git diff` on the mutated file was empty. Comments, documentation, test names and the earlier status tables were treated as unverified claims. "Confirmed" means traced in code or shown by a test run. "Suspected" means plausible from the code but not run.

---

## Executive summary

- **W6 is only partly fixed** (X2).
  - The reserve bounds how much the queue can grow. That part holds, and the mutation check shows it.
  - But anyone can use the reserve up. Behind one shared client key, `per_client + 60` requests for random addresses (80 an hour) lock every user out of password resets again. A proof-of-concept run confirmed this.
  - With the proxy configured correctly, about 10 networks fill the global ceiling, and 60 more requests empty the reserve.
  - The exploit test sends exactly `per_client` requests, so it never touches the reserve.
- **Sign-up gives away whether an account exists** (X1, Medium, confirmed by a test run).
  - A sign-up claims the requested username only when the address is unknown.
  - So the attacker signs up `victim@x` with a fresh username U, then signs up their own address with U. A "choose another username" mail means the victim has no account. A confirmation link means they do.
  - This defeats the T12 design that the whole request path was built around.
- **Redeeming a token has no limit and hashes the password before taking the lock** (X3, suspected). One valid token the attacker obtained for themselves lets them start an unbounded number of concurrent Argon2 computations, about 19 MiB each. The token's entropy is fine: brute force is not a concern.
- **The rest of the wiring is careful:**
  - Links are built from `app.base_url`, never from `Host`.
  - Tokens travel in the POST body. Token pages send `no-store` and `no-referrer`. The address bar is cleaned.
  - Redemption goes through the gate's token-holder entry points.
  - A reset bumps the epoch and deletes every token in the same transaction. A blocked account cannot be reset. Nothing logs anyone in.
  - Plugins have no path to mail.
  - The `Referrer-Policy` change cannot be used by plugins.
  - Closed sign-up answers 404 on every handler.
- **Part A:**
  - W1, W2, W5, W8 and W10 are verified fixed. Each was mutation-checked.
  - W3 and W4 hold for the reported attacks. But the W3 fix introduced a regression that can make adoption impossible (X13), and W4's reset is rolled back in the kernel (X14).
  - W6 and W7 are partly fixed. W9 is open, as recorded.
- **Smaller points** (X4–X12, X15):
  - pending sign-ups can be renamed or blocked by a stranger;
  - production accepts an `http://` `base_url` for links that carry tokens;
  - overly broad `trusted_proxies` are accepted;
  - gaps in W6's proxy detection;
  - the self-service writes to `users` happen outside the gate and are not audited;
  - missing `Cache-Control` on the public account pages;
  - housekeeping.

## Part A — verdicts on W1–W10

| Finding | Verdict | Evidence | What remains |
|---|---|---|---|
| W1 | Verified fixed | `authority_to_run` (`governance/plugins.rs:182-192`) requires full authority whenever `removed` is non-empty, on enable (`:395-396`), approve (`:443-447`), activate (`:765`) and rollback (`:798`). Approve re-checks under the lock that nothing beyond the review's list is removed (`manager.rs:2505-2525`). Recovery is full-authority only; the command line runs as the operator. Mutations: guard disabled → test fails at `admin/tests/sixth_review.rs:133`; enable alone reverted → fails at `:185`. | X15 (a retention side door). Activate and rollback need full authority but no step-up (Info). |
| W2 | Verified fixed | `ledger_problems` (`state.rs` ~`:1015-1080`) has two independent guards: duplicate `entry_hash` or MAC refused; `seq == index` and `prev` = the preceding hash, with `seq` inside the MAC. Covers every entry kind. Mutations: either guard removed alone → test still passes (the other catches it); both removed → fails at `review6.rs:169`. | The test detects only the removal of both guards. Add one test per guard. |
| W3 | Fixed for the reported attacks | Adoption with a surplus becomes Pending and needs an explicit decision (`adopt_ledger_key_decided`; command-line `ledger_adopt` re-reads under the lock and needs exact hash equality and full authority). `already_keyed` requires an authentic `Adopted` entry. Mutation: `already_keyed` reverted → `w3_a_forged_adoption_checkpoint…` fails at `:290`. | **X13: a regression.** During Pending, any gated plugin action appends a keyed entry, after which adoption is refused for good. |
| W4 | Fixed for the reported scenario | The soak clock starts only when no reasons remain (`manager.rs:1987-1997`). It is reset on staging with reasons, Refuse, a `replacement` error, reject, supersede and evict. A reset clock ignores attestations (`:213-221`). Mutation: old behaviour restored → all four `w4_` tests fail. | Removing only the reject reset (`:2630`) leaves the tests green: no test covers rejecting a candidate whose clock is running. X14: in the kernel, the Refuse and error resets are rolled back. |
| W5 | Verified fixed | The `soaked` shortcut is gone. `promote_soaked` (`:3168`) re-runs `install_package`, and the wait comes from the ledger's soak clock (rebuilt at every open). Mutation: wait skipped → `w5_…` fails at `:417`. | Depends on a ledger key (W10). |
| W6 | **Partly fixed** | Production refuses an internal bind with no proxy decision (`settings.rs` `needs_proxy_decision`). The runtime detector notes the warning (`client.rs` `watch_proxy`). The fallback now draws from a 60-per-class reserve (`delivery.rs:375-394`); the auth flow's per-IP budget is no longer charged again in the worker (`notifier.rs:339`). Mutations (run): fallback also charged to the client buckets → `w6_one_shared_client_key…` fails at `:104`; reserve dropped from the fallback → `w6_past_the_ceiling…` fails (10,000 admitted). Kernel `w6_` tests pass. | **X2:** the reserve can be used up, and the test stops exactly before it. X6, X7: proxy configuration gaps. |
| W7 | Partly fixed | Type-level restriction hooks of enabled or held plugins block rename, delete and import, including the dry run (`kernel/plugins.rs:758-825`). | Disabled plugins and staged candidates bound by name only produce a warning. Enabling or approving them later does not re-check. Disabled plugins with type-level hooks get no warning. Deleting a field is not covered (as admitted). No mutation run. |
| W8 | Verified fixed | `reject_reserved` (`module.rs:45-55`, called at `app.rs:622`) covers `kernel`, `entity`, `auth`, `system`, `jobs`, `mail` and `cache`. Hook providers are bound to the module name by `Registrar` (`module.rs:145-146`). Plugin providers are `plugin_<id>`. Mutation (run): call removed → the test fails with "a module named `kernel` was accepted". | — |
| W9 | Not fixed (recorded as open) | Recorded in ROADMAP. Not re-examined. | As in the sixth review. |
| W10 | Verified fixed | `check_ledger_key_at_startup` (`governance/plugins.rs:1308-1338`) refuses to start, or with the explicit setting warns and audits as the system. The first install is refused (`check_ledger_key_for_install`, `:324`). Mutation (run): startup check made a no-op → two of the three `w10_` tests fail (`:101`, `:142`); the third tests the install refusal, which is a separate guard. | — |

## Part B — new findings

### X1 (Medium). The username a sign-up holds tells whether an address has an account.
- **Where:** `crates/corlith-auth/src/account.rs:155-195` (`request_registration`).
  - When no account uses the address, `insert_pending` writes a `users` row that holds the requested username (`:188`).
  - When an account does (`:184-187`, `AlreadyRegistered`), nothing is written, so the username stays free.
  - A later sign-up that asks for the same username gets `UsernameUnavailable` (`:175`, `:190`), mailed to the address *that* request gave (`:151-154`), which the attacker reads.
- **Attack:** registration must be open. Call the victim's address V and the attacker's own address A.
  1. `POST /register {username: "u7f3k", email: V}`.
  2. After the worker has run (seconds), `POST /register {username: "u7f3k", email: A}`.
  3. If A receives "Choose another username", V has no account. If A receives a confirmation link, V is registered (active or blocked).
  - **Cost:** two requests per probe. The per-address budgets do not bind, because A can be `me+N@attacker` (plus-addresses are not folded), and per-IP budgets bind per IP only.
  - **Side effect:** V receives one notice per probe. It is not always "Confirm your address", which a careful victim might report. A registered victim receives an "already registered" mail.
- **Shown by:** a temporary test (removed) in `crates/corlith-mail/tests`, on Postgres. When the probed address existed, the attacker's mail was "Confirm your email address for Example" with a token. When it did not, the attacker's mail was "Choose another username for Example" with no token.
- **Fix at the invariant:** whether a username is free must not depend on the state of another address. Either:
  - claim no username at sign-up time, and choose it on the verify page, where only the inbox owner is; or
  - hold the requested username for the same TTL in *every* branch (known, unknown, pending variant), for example in a `username_holds` table that is pruned like pending sign-ups.

  Add an exploit test: a probe of a known address and a probe of an unknown one, followed by the same second request, must produce the same notice.

### X2 (Medium, the W6 residual). The reserve can be used up, so one client still locks everyone out of resets.
- **Where:**
  - `crates/corlith-mail/src/delivery.rs:375-394`: the fallback charges `recipient + reserve`, and the reserve is `RESERVE_PER_WINDOW = 60` per class and hour (`admission.rs:40`, `:536-543`).
  - The recipient bucket is keyed on the address *as asked*, so random addresses each get their own bucket.
- **Attack 1 (shared client key, the case W6 was about):** from one client, `per_client` (20) reset requests for random addresses, then 60 more. Every later reset request from that key, for any address, is throttled for the rest of the hour. 80 requests an hour keep it so.
  - The production start-up refusal covers only internal binds (`settings.rs`, `needs_proxy_decision`).
  - A container that binds `0.0.0.0` behind a proxy only gets the runtime warning (X7).
- **Attack 2 (proxy configured correctly):** fill the global ceiling (2000, at most 200 per /24 or /48, so 10 networks: cheap with IPv6), then 60 random addresses to empty the reserve. For the rest of the window, no user whose request reaches the ceiling can get a reset mail. Before W6 the per-recipient fallback was charged against the client and network buckets but had no shared cap. So a user's first request of the hour was always admitted.
- **Shown by:** a temporary test (removed), on Postgres. It sent `per_client + RESERVE_PER_WINDOW` random requests from one key, then one for alice. The outcome was `Throttled { retry_after: 3600s }`.
  - The committed test `w6_one_shared_client_key_cannot_lock_a_real_user_out_of_resets` (`crates/corlith-mail/tests/sixth_review.rs:94`) stops at `per_client`, so it never touches the reserve.
  - `docs/ROADMAP.md` records the drain as an open item. That records the trade-off; it does not fix W6's invariant.
- **Fix at the invariant** ("no client or network can lock out someone else's first reset request of the hour"):
  - cap each client and each network's share of the reserve (for example, a network may draw at most `reserve / 10`), so draining it takes many networks, as filling the ceiling does;
  - make the reserve scale with the ceiling and be configurable;
  - extend the exploit test to `per_client + RESERVE_PER_WINDOW + 1` requests from one key, and to "ceiling filled by N networks, then the reserve drained by one".

### X3 (Medium-Low, suspected). Unthrottled redemption runs Argon2 before the token is consumed.
- **Where:**
  - `crates/corlith-kernel/src/governance/mod.rs:2010-2051`: `verify_email` and `reset_password` call `prepare_*` before the lock.
  - `crates/corlith-auth/src/account.rs:232-259`: `prepare_*` peeks the token without consuming it, then hashes.
  - `crates/corlith-auth/src/password.rs:225-229`: `spawn_blocking`, with no concurrency bound. Argon2 defaults to m=19 MiB.
- **Attack:** the attacker signs up an address they control (registration open), or requests a reset for their own account, to get one valid token. They then fire several hundred concurrent `POST /verify` (or `/reset-password`) requests with that token and a password that meets the policy.
  - Each request passes the peek and starts a hash before the first one takes the lock and consumes the token.
  - Up to the blocking pool's 512 threads: about 10 GB of hashing memory, and the pool is saturated, so logins stall.
  - Each new token gives another burst; sign-up and reset requests are budgeted at 20 per IP per hour.
  - The login path does not have this problem: it records the attempt and counts it against the per-IP limit *before* hashing.
- **On brute force (the open item):** not a concern. The secret is 32 random bytes and is compared as a SHA-256 digest in constant time (`token.rs:58-80`). Bogus tokens are refused before any hashing or lock. The real cost of having no redemption limit is X3.
- **Fix:**
  - bound hashing concurrency inside `PasswordHashing` (a semaphore of about 2×CPU, with a short queue timeout that answers "busy");
  - claim the token (mark it "redeeming", or take a row lock) *before* hashing, so only one redemption per token hashes;
  - add a per-IP budget on redemption POSTs.

  Exploit test: N concurrent redemptions of one token must cause at most one hash (the counter `counters.verifications` and the dummy count are already there to assert on).

### X4 (Low). A stranger can steer or block a pending sign-up.
- **Where:** `crates/corlith-auth/src/account.rs:158-183`, and `prune_pending` at `:455-476`.
- **Attack (a), knowing the exact pending address:** anyone can re-request it with another username. This renames the pending account and replaces its link: the victim's mailed link stops working, and the account they then confirm carries the attacker's username. Limited to 3 per address per hour.
- **Attack (b), a case variant:** the attacker signs up `Victim@Example.com` before the owner does. The owner's later `victim@example.com` takes the "variant" branch: Accepted, nothing sent. Re-requesting the exact variant once a day issues a fresh token, so `prune_pending` never removes it. The owner's sign-up is blocked indefinitely. Their only way in is the attacker-triggered mail, under the attacker's username.
- **Also:** an administrator can assign roles to a pending account (`assign_roles` does not check status). A stranger can later rename that account (a).
- **Fix:**
  - only the token holder may change a pending sign-up: a repeat request re-sends the *same* username's link and never renames;
  - a variant request for a pending address gets the same treatment as the exact one;
  - cap how long a pending sign-up lives (from `created_at`) regardless of fresh tokens;
  - refuse role assignment to pending accounts, or show it clearly.

### X5 (Low). Production accepts an `http://` base URL for links that carry tokens.
- **Where:**
  - links come from `app.base_url` (`crates/corlith-kernel/src/mail.rs:167`, `notifier.rs:84-86`);
  - production validation checks only that `base_url` is not the default (`crates/corlith-core/src/settings.rs:1141-1150`);
  - the e2e `app-closed` service runs `production` with `http://127.0.0.1:8081`.
- **Attack:** a site configured with an `http://` public URL mails reset and verify links whose tokens cross the network in the clear. Anyone on the path can redeem them first.
- **Fix:** in production, refuse a non-`https` `base_url` while password reset or sign-up is enabled, unless the host is loopback.

### X6 (Low, configuration). An overly broad `trusted_proxies` is accepted.
- **Where:** `settings.rs:1132-1135` (parse only) and `crates/corlith-kernel/src/client.rs:24-53`. When every hop is trusted, the walk ends at the leftmost hop, which the client wrote.
- **Why now:** W6's start-up error tells operators to "set http.trusted_proxies to your proxy's address or network". An operator who answers `0.0.0.0/0` or `::/0` lets every client choose its own key per request. That defeats per-client and per-network mail admission and login throttling, leaving only the global ceiling and the drainable reserve (X2).
- **Fix:** refuse `/0` and other very short public prefixes (or any range containing public addresses without an explicit `trust_public_proxies`). Also stop the walk at the leftmost hop rather than believing it.

### X7 (Low, W6 detection gaps).
- A production container binding `0.0.0.0` behind a reverse proxy is not refused, because `binds_internally` is false. This is the common deployment. It is detected only at runtime and only shown on `/healthz` and the dashboard (`client.rs` `watch_proxy`).
- A proxy or NAT that adds no forwarding header (Docker's userland proxy, some TCP load balancers) is never detected. Every visitor shares the peer address without any warning.
- **Fix:**
  - also refuse (or require `behind_proxy`) in production when the runtime detector fires for the first time: fail health with a clear state, not just a line;
  - document the header-less case;
  - consider warning when a single peer address accounts for most of the distinct sessions.

### X8 (Info). Self-service writes to authority tables bypass the gate and the audit.
- **Where:** run by the `mail.account_request` job in the worker (`crates/corlith-mail/src/notifier.rs:340-357`), outside the authority gate, with no audit record:
  - `request_registration` inserts `users` rows, renames pending ones and deletes expired ones (`prune_pending`);
  - `issue_token` writes `user_tokens` and does a no-op update of `users`.
- **Why the tripwire misses it:** `crates/corlith-kernel/tests/authority_writers.rs` does not list `request_registration`/`request_password_reset` as raw mutators, and `governance::WRITERS` does not mention them.
- **Why it matters:** pending accounts have no authority, so nothing is exploitable today. But self-made accounts appear without a `user.create` record, and a pending account that holds administrator-assigned roles (X4) can be renamed or deleted unaudited.
- **Fix:**
  - record sign-ups (`user.sign_up`, as the token-holder/anonymous actor) from the job through the gate, or document the exception in `WRITERS`;
  - make the tripwire name these methods so a new caller is a conscious decision.

### X9 (Info). The public account pages carry no `Cache-Control`.
- `token_page` sets `no-store` on the verify and reset pages and their redirects (`crates/corlith-admin/src/account.rs:85-90`).
- `GET /register`, `/forgot-password` (and `/login`, which predates this change) set nothing, and the session layer may set a cookie on them.
- None of them is a `.page` route, so the page cache never stores them; that part was verified. But a shared cache configured to "cache everything" could store one, cookie included.
- **Fix:** a default `Cache-Control: no-store` (or `private, no-cache`) for every dynamic response that the page cache did not stamp.

### X10 (Info). Housekeeping with an availability angle.
- **`AccountRequests` reference cycle** (ROADMAP): harmless for the server binary, which runs until it exits. For an embedder or a test harness that builds and drops applications, every dropped instance keeps its database pool open: an availability problem on Postgres's `max_connections`. Capture the handler's `AccountRequests` weakly.
- **Unpruned `mail_rate_counters`:** rows are created only for admitted requests (a throttled charge rolls back). So growth is bounded by admissions: at most about `global + reserve` client rows plus network rows per class and window, a few MB a day under constant attack. `mail_deliveries` is bounded by the send budgets. This is a slow leak, not a denial of service. Prune both by `window_start`/`sent_at`.
- **Pending sign-ups after registration closes:** `prune_pending` runs only inside `request_registration`, so once sign-up is closed, pending rows and their tokens are never removed, and their links answer 404.

### X11 (Info). A mistyped mail password can be echoed in the start-up error.
- `mail_settings` (`crates/corlith-kernel/src/mail.rs:86-87`) wraps serde's message.
- For `password = 123456` (an integer), serde_json's message is `invalid type: integer `123456`, expected a string`, which puts the secret in the start-up error and the log.
- Suspected, from serde's behaviour; not run.
- **Fix:** map deserialization errors of `password` to a fixed message, or parse `password` as `SecretText` with its own error.

### X12 (Info). The e2e compose files.
- Every published port is bound to `127.0.0.1` (8080, 8081, 18269, and 18260 in `compose.yaml`). The mail catcher's SMTP port is not published. Nothing listens on `0.0.0.0` on the host.
- The e2e files hard-code a ledger key (`e2e0…`), an admin password and `ALLOW_PLAINTEXT`, and run `production` with an `http` base URL.
- Fine for a test stack, but these values must never seed a real configuration. Add a production start-up refusal for the literal e2e ledger key (cheap), or a comment at the top of each file.

### X13 (Medium-Low, availability; a regression from the W3 fix; traced, not run). A pending adoption becomes permanently impossible.
- **Where:** while adoption waits (Pending), the manager is opened with the key and trusts nothing in the ledger. In `open_authenticated` (`crates/corlith-plugin/src/manager.rs:1085-1125`), every revocation in the state row is "missing", so it is appended as a keyed entry. Any gated plugin action during Pending (disable, uninstall, revoke, the Soak entries `maintain` writes) appends too.
- **Effect:** once one authentic entry exists, `ledger_adoption_needed` is false and `adopt_ledger_key_decided` refuses ("already authenticated"). The pre-key entries stay untrusted for good, every plugin stays held, and the Pending warning disappears. `corlith plugin ledger-adopt` builds the application first, so it hits the same open path.
- **Fix:** while adoption is pending, append nothing (open read-only, skip the missing and persist steps). Alternatively, let `already_keyed` ignore authentic entries written after an unadopted surplus. Test: Pending, then any plugin action, then `ledger-adopt` must still succeed.

### X14 (Low; traced). In the kernel, the soak reset on Refuse or a `replacement` error is rolled back.
- **Where:** `hold_back` writes the reset (`manager.rs:1970`, `:1932`), but `settle` drops the gate's transaction on `Err` (`governance/plugins.rs:289-292`).
- **Effect:** a running clock survives a refusal, and a refused release is never marked to ignore attestations. The plugin-crate test uses a non-transactional store, so it cannot see this.
- **Fix:** return the refusal as a committed outcome, or record the reset in a gated step of its own. Add a kernel-level test.

### X15 (Low; suspected). Retention can push the last enforced version out, so enabling "removes nothing".
- **Where:** `enable`'s removed list compares against the active version plus the retained versions (the newest 3 plus `previous`; `prune`, `manager.rs:4804`).
- **Attack:** while the plugin is disabled, a limited `plugin.administer` actor installs three newer versions, which do not stage. The version with the restriction is pruned, so the list is empty and the actor can enable alone.
- **Impact:** bounded. The restriction was not in force, since disabling required full authority. But W1's route (b) is reopened.
- **Fix:** keep the last enforced restriction set in the record, independent of retention, and compare against it.

### Checked and sound (no finding)
- **Request path is address-independent:** one admission transaction and one deduplicated insert, the same work and response for any address. Throttling depends on the client and on the address *as asked*; the auth flow's folded per-address budget runs in the worker. Flash text is fixed. Reset requests accept addresses only. Verified against pending, verified, blocked and case/compatibility variants. Links always go to the *stored* address, never to the typed variant.
- **Tokens:**
  - 256-bit secret; only its hash is stored.
  - One live token per purpose.
  - Purpose is checked at redemption (`account.rs:618`), so a verify token cannot reset a password or the reverse.
  - Single use under concurrency (`consume` requires `deleted == 1` in a write transaction).
  - Never in a job payload, log or audit row. The access log records the path only (`corlith-http/src/access_log.rs:49`).
  - Read from the URL only to fill the form; posted in the body; the address bar is reduced to the path (`ChoosePassword.tsx`).
  - The redirect after a failed attempt puts the token back into the URL (`account.rs:257-262`) under `no-store` and `no-referrer`. The page cleans it again, but the URL lands in browser history once more (Info).
- **Reset:**
  - `store_password` → `end_credentials` bumps `credential_epoch` and deletes every token in the redemption transaction (`user.rs:1237-1275`).
  - Sessions are checked against the epoch on every request from the database (`kernel/principal.rs:103-117`), so this holds on every session backend.
  - Blocked accounts are refused (`account.rs:398`). Pending accounts never receive reset tokens. Any status change deletes tokens (`user.rs:757`).
  - Nothing signs anyone in.
  - The password-changed notice goes only to an active, confirmed address and needs a token or an administrator action to trigger. It can be throttled away only by an attacker who already holds the token, and that token was mailed to the same inbox.
- **Admin actions:**
  - `resend-verification` checks `user.administer` twice (handler and gate), checks pending status and open sign-up, and is audited (`user.resend_verification`).
  - Suppress/unsuppress check the restricted `mail.administer` and are audited in family `mail.`, in the same hash chain (`run_action` → `lock.record`).
  - The mail operation runs outside the lock (`governance/mod.rs:408-445`), so a slow SMTP `mail test` does not hold the gate.
  - CSRF is global for unsafe methods.
- **Closed sign-up:** `registration()` is the first statement of all four sign-up handlers, before any input is read. `/verify` is closed too. The Inertia partial reloads go through the same handlers. Only a malformed body on a closed site answers 400 instead of 404 (Info).
- **Plugins cannot reach mail:**
  - no host function sends mail;
  - plugins cannot enqueue jobs (`kernel/plugins.rs:1292`);
  - `mail` is a reserved module name, so the mail producer cannot be handed out (`module.rs:24-31`);
  - plugin response headers are allow-listed to `content-type`, `cache-control`, `content-language`, `etag` and `last-modified` (`corlith-plugin/src/response.rs:58-63`).
- **`Referrer-Policy`:** with the allow-list above, only compiled-in Rust handlers can set it. The default still applies to every other response, including fallbacks and errors, because the layer wraps the router. The only handler that sets it today is `token_page` (`no-referrer`). Holds.
- **Settings:**
  - `[mail]` unknown keys are refused (`kernel/mail.rs:77-85`).
  - The password is redacted in `Debug` and `Serialize` of both `MailSection` and `MailSettings`.
  - The admin Mail page shows kind, host, port, TLS mode and sender only.
  - Plaintext SMTP is refused in production without `allow_plaintext`, and credentials are never sent over plaintext to a non-loopback host.
  - A site that opens sign-up without a transport does not start.
- **Header injection:** usernames are `[A-Za-z0-9._-]`. Addresses are shape-checked, then parsed by `Mailbox`. Subjects and headers refuse CR, LF and other line breaks (`message.rs:149-170` and its tests).
- **Hosts in links:** links come from `app.base_url` only; the `Host` header plays no part (subject to X5).

## Answers for the owner

**(1) Is the mail and self-service wiring acceptable to keep enabled by configuration as it stands?**
- **Password reset: yes, with X2 fixed soon.** It is on by default whenever SMTP is configured. Its confidentiality properties hold: no enumeration was found on `/forgot-password`, and tokens are handled correctly. Its weaknesses are availability: X2 is a reset lockout for 80 requests an hour behind a shared key, and X3 is suspected. Neither leaks or takes over accounts. A site behind a proxy must set `trusted_proxies` precisely (X6, X7).
- **Open sign-up: no, not until X1 is fixed.** Sign-up is off by default. Opening it hands any anonymous visitor a cheap account-existence oracle (X1), which is exactly what the asynchronous request path was built to prevent. X4 lets strangers block or steer sign-ups. X3 is easiest to trigger with sign-up open, because sign-up mints tokens for free. Until then, document `accounts.registration = "open"` as leaking account existence.

**(2) What must be true before `corlith-media` (uploads) is wired in?**

The sixth review's preconditions, and where each stands now:
1. **F10a and F10b independently re-verified** (upload sniffing, SVG handling, serving headers, storage-path confinement, the limiter defaults and the codec deadline). **Does not hold:** the media crate is unchanged since `af1337e`, and no reviewer has verified those fixes. This review did not cover them.
2. **A test showing that a page touching media is not cached once the media module registers its access hooks.** **Partly holds:** the V7 rule is generic and still in force (`pages.rs:375-397`: any provider other than `kernel` or `cache` on a read hook bypasses the cache). There is no media-specific test, because media is not wired.
3. **Media's provider name is not `kernel` or `cache`.** **Holds structurally:** W8 makes every reserved name a build error (verified; see Part A).

New preconditions from this review:
4. **The upload limiter's per-requester key must not be the bare client address while X6 and X7 stand,** or one proxy key holds every slot. With open sign-up, accounts are cheap to mint, so per-account limits need a network or global cap too.
5. **Any upload page that carries a secret must reuse `token_page` (`no-store`, `no-referrer`), and media URLs must never carry one.** The default `Cache-Control` gap (X9) should be closed first.

## What was run

All runs used `CARGO_TARGET_DIR=…/target/agents/review7` against the compose Postgres. Every temporary file was removed, and every mutated file was restored with `git checkout`; `git diff` on it was empty.

- **Proof-of-concept tests** (a temporary `crates/corlith-mail/tests/review7_poc.rs`, deleted):
  - `poc_reserve_drain_locks_out_resets` (X2): alice's request was throttled for 3600 s;
  - `poc_registration_username_oracle` (X1): a known address produced a confirmation link to the attacker, an unknown one a "Choose another username" mail.
- **W6, mail:** `cargo test -p corlith-mail --test sixth_review` with two mutations of `delivery.rs`. Fallback also charged to the client buckets → the shared-key test failed. Reserve dropped → the ceiling test failed with 10,000 admitted. Restored.
- **W8:** the `reject_reserved` call in `app.rs` commented out → `w8_…` failed ("module named `kernel` was accepted"). Restored.
- **W10:** `check_ledger_key_at_startup` made a no-op → two `w10_` tests failed. Restored.
- **W6, kernel:** `w6_` tests run unmutated: pass.
- **W1–W5:** mutations as listed in the Part A table, run by a second reviewer agent working for this review in its own target directory (`…/review7/helper`). It also traced X13–X15.
- **Not run:** X3 (concurrent redemption), X11, and anything on MySQL/MariaDB or SQLite. The frontend and e2e suites were not run.

## Status

| ID | Title | Severity | Status |
|---|---|---|---|
| X1 | The username a sign-up holds tells whether an address has an account | Medium | open — shown by a temporary test |
| X2 | The reserve can be used up, so one client still locks everyone out of resets (W6 residual) | Medium | open — shown by a temporary test |
| X3 | Unthrottled redemption runs Argon2 before the token is consumed | Medium-Low | open — suspected (traced, not run) |
| X4 | A stranger can steer or block a pending sign-up | Low | open |
| X5 | Production accepts an `http://` base URL for links that carry tokens | Low | open |
| X6 | An overly broad `trusted_proxies` is accepted | Low | open |
| X7 | W6 detection gaps (`0.0.0.0` binds, header-less proxies) | Low | open |
| X8 | Self-service writes bypass the gate and the audit; the tripwire does not name them | Info | open |
| X9 | Public account pages carry no `Cache-Control` | Info | open |
| X10 | Reference cycle, unpruned mail tables, pending rows after sign-up closes | Info | open |
| X11 | A mistyped mail password can be echoed in the start-up error | Info | open — suspected |
| X12 | e2e compose secrets and unsafe settings could seed a real configuration | Info | open |
| X13 | A pending ledger adoption becomes permanently impossible after any keyed append (W3 regression) | Medium-Low | open — traced, not run |
| X14 | In the kernel, the soak reset on Refuse or a `replacement` error is rolled back | Low | open — traced |
| X15 | Retention can push the last enforced version out, so enabling "removes nothing" | Low | open — suspected |
