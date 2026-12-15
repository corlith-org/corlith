# Eighth-pass security review — 2026-12-14

**Scope.** Branch `foundation` at `181230d`, in three parts:

- **A.** The seventh review's fixes, diff `7b7f25c..181230d`: X1–X15, the W7 remainder, the W2/W4 tests, W9 and the gated manager opens.
- **B.** The new crate `crates/corlith-text` (commit `7b7f25c`).
- **C.** `crates/corlith-media`: an independent check of F10a/F10b and of content sniffing, SVG handling, serving headers and storage-path confinement.

**Nature of the review.** Reading and tracing only. The machine was short of memory, so nothing was compiled, built or run: no cargo, npm or docker command, no tests, no mutation checks. The reviewer did not write any of this code.

How to read the labels:

- **Traced:** I followed the code path in the source.
- **Suspected:** plausible from the code, but some link was not followed, or depends on runtime behaviour.
- Comments, docs, test names and the ROADMAP were treated as claims, not evidence.

The commit message of `181230d` says the full test pipeline **did not complete** on this tree. So no exploit test named below has been seen to pass, nor seen to fail without its guard. Every verdict of "fixed" below means "fixed by reading". The checks that would confirm each one are listed at the end.

---

## Summary

- **The X1 oracle is gone by construction (traced).**
  - A sign-up now takes an address only (`corlith-auth/src/account.rs:233-301`).
  - The username is chosen on the verify page, by whoever holds the link (`:346-362`, `:444-501`).
  - Nothing an attacker sees for their own request depends on another address's state.
  - The request path reads no accounts (`corlith-mail/src/notifier.rs:380-408`).
  - Known, unknown, pending and blocked addresses each cause exactly one notice, sent only to the stored address.
  - The remaining differences sit in the worker: writes, gate-lock hold time, and whether an SMTP send happens on reset. They are visible only through a weak queue-occupancy side channel (Y2).
- **X2 is improved but only partly fixed.**
  - The fixed hourly reserve, drainable by 80 requests, is replaced by a bound on *waiting* overflow jobs (`delivery.rs:395-420`).
  - Its invariant now holds only while the worker drains faster than the attacker refills.
  - "Waiting" counts jobs in retry or deferral. So jobs an attacker can make slow, such as transient SMTP failures for an attacker-controlled domain or the send budget, hold places for minutes at a cost of a few requests per minute. This is cheap for the sign-up overflow and expensive for the reset overflow (Y1).
- **X3 is fixed in-process (traced).**
  - Budgets per client IP and per token are charged before the token lookup and before any hash (`account.rs:384-405`).
  - An in-process claim lets only one redemption of a token hash (`:427-434`).
  - Argon2 has a semaphore of 2 × cores (`password.rs:140-161`).
  - An attacker who does not know a token's id cannot spend its budget.
  - I found no permit leak or deadlock.
  - Residuals:
    - claims are per process (recorded);
    - the hashing queue has no bound or timeout (Y7);
    - behind a mis-declared proxy, the per-IP redemption budget is shared by everyone.
- **X5–X7 and X12 are fixed as start-up refusals (traced).** The forwarded-address walk is correct for the case X6 named. But trusting an internal range of any width (`10.0.0.0/8`, `fc00::/7`) still lets any host in that range choose its own client address (Y3).
- **X8 and X10 are fixed (traced).** Every self-service write goes through the gate and is audited without addresses or tokens. The request handlers hold `AccountRequests` weakly. Pending sign-ups and mail tables are pruned on a schedule. Counter pruning ignores admission windows longer than 24 h (Y6).
- **X13, X14, X15, W7 and W9 are fixed for the reported attacks (traced).**
  - Pending-adoption mode cannot be used to avoid recording anything:
    - revocations taken meanwhile are kept in the state row and appended by the first open after the adoption;
    - every other ledger fact refuses the change;
    - every plugin stays held.
  - Lock order between the plugin lifecycle mutex and the gate: I traced every path and found no inversion.
  - New Low items:
    - Y10: `reject` clears structure notes that only concerned the candidate;
    - Y11, Y12: the two residuals the fix agent recorded, assessed below.
- **corlith-text: no script execution, dangerous URL, CSS injection or DOM clobbering found by reading.**
  - The design is sound: allow-list over a fixed reviewed universe, foreign content and raw-text elements dropped with their subtrees, and a fixed-point re-parse check.
  - There is no way to build `SafeHtml` outside the crate.
  - The main precondition for wiring is about *context*: `SafeHtml` is safe only as element content, and nothing in the type stops a template from placing it in an attribute (Y4).
- **corlith-media.**
  - Sniffing, SVG checking, serving headers and path confinement hold (traced).
  - F10a holds for the anonymous class.
  - F10b rests on a cost model that cannot be checked by reading.
  - With sign-up now viable, three self-registered accounts fill every signed-in upload slot (Y5).

## Part A — verdicts

The diff touches 74 files. Evidence is at `181230d`.

| ID | Verdict | Evidence | Remains |
|---|---|---|---|
| X1 | **Fixed (traced)** | `SignUp` carries `email` only (`account.rs:108-119`). `start_registration` (`:233-301`): pending, in any spelling → fresh link to the stored address, nothing renamed. Known → `AlreadyRegistered` to the stored address, no write. Unknown → `insert_pending` with placeholder `pending-<id>` (`:172-174`, `:699-734`). Username chosen and checked at redemption (`:359-360`, `:462-485`). Uniqueness under a race: `users_username_key` is on `username_folded` (`schema.rs:59`), so the folded race fails at the update (`:479-484`). The compatibility-form refusal (`:160-168`) depends only on the input. Request path: shape check, then admission, then one deduplicated insert; no account read (`notifier.rs:359-408`). | Worker differences are visible only via Y2. A token holder can probe usernames at 10 per token and 30 per IP per hour (username enumeration only, Info). Placeholder shape (Y8). |
| X2 | **Partly fixed** | The overflow job is admitted against the per-recipient allowance plus a count of waiting overflow jobs, under a lock row (`delivery.rs:395-420`, `:585-601`). The bound is on what waits, `OVERFLOW_WAITING = 50` (`admission.rs:55`). "Once per address asked about per window" is keyed on the canonical address as asked, not on accounts: **not an oracle (traced).** A victim-targeted use (the attacker spends the victim's allowance) also sends the victim a valid link, unless the attacker first spent the victim's auth budget of 3 per hour, which itself sent the victim three links. So it is not a lockout of a specific victim (traced). | Y1: deferred and retrying jobs count as waiting, the worker is shared, and a sustained flood at worker speed still locks out users routed past the buckets. The tests (`mail/tests/seventh_review.rs:157-245`) always let the worker drain the queue before the user's request. |
| X3 | **Fixed in-process (traced)** | Budgets are checked before the lookup, keyed `token:<id>` and per IP bucket (`account.rs:384-405`). A malformed token is refused with nothing recorded, and a throttled attempt is removed again (`throttle.rs:108-…`). The claim is taken after the checks and before the hash; it travels in `PreparedPassword` and is released on drop, cancellation included (`account.rs:176-207`, `:427-434`; `user.rs` `PreparedPassword`). Hash semaphore (`password.rs:140-161`): the permit moves into the blocking closure and is released when the work ends, even if the caller is cancelled or the work panics. I found no deadlock: the claim is a short std mutex, the gate is waited for while holding a claim, and no gate holder waits for a claim. Lockout of an unknown token: needs its id (UUIDv7 with a 74-bit random part), so **impossible** (traced). | Per process (ROADMAP). `TOKEN_BUSY` is reachable only after a valid peek, so only a holder sees it. The semaphore waits without bound (Y7). With `behind_proxy = false` set wrongly, 30 bogus redemptions per hour from anyone block all redemptions behind that address. |
| X4 | **Fixed (traced)** | A repeat request for a pending sign-up (any spelling) issues a fresh link to the *stored* address and never renames (`account.rs:265-273`). The lifetime is capped from `created_at` (`:684-687`). Role assignment to a pending account is refused (`governance/mod.rs:1456-1458`). | Recorded residual: the first requester decides the stored case spelling. Pending accounts that were given roles before this fix keep them (not migrated). |
| X5 | **Fixed (traced)** | `settings.rs:1280-1287`: production refuses a non-`https://` `base_url` unless `allow_insecure_base_url`. The check is case-sensitive (refuses `HTTPS://`), which is conservative. | — |
| X6 | **Fixed for the reported configuration (traced); see Y3** | `too_broad` (`settings.rs:184-215`) refuses public ranges wider than /24 or /48, and wider than /8 or /16 even with `trust_public_proxy_ranges`. `::ffff:…/96`-style entries canonicalise to IPv4 with an invalid prefix and are refused (`:117-137`). Walk (`client.rs:25-62`): every hop is canonicalised (mapped IPv6 → IPv4) (`:65-72`). Several header lines are concatenated in order. A malformed hop stops the walk at the last known-real address. When every hop is trusted, the right-most appended hop is used. | Internal blocks are accepted at any width (Y3). |
| X7 | **Fixed (traced)** | `proxy_decision` (`settings.rs:245-275`) applies on every bind. `behind_proxy = true` without proxies is refused. The runtime detector still warns when `trusted_proxies` is empty and a forwarding header arrives from an internal peer (`client.rs` `through_unknown_proxy`). | Header-less proxies (recorded). |
| X8 | **Fixed (traced)** | `governance/mod.rs:2023-2091`: sign-up, reset and prune run under the gate. Audited as the token holder, or as the system for prunes. The target is `username (id)`, never an address or token (`:984-989`). The raw methods need the gate's witness (`account.rs:239`, `:514`, `:626`). Only the job (a payload with an address, written by the request path) can trigger them. Plugins cannot enqueue, and the `mail` producer is reserved. The job acts on the address it carries, so it cannot be made to act for another account (traced). | Every admitted request job takes the gate lock (recorded in ROADMAP). Audit growth (Y9). |
| X9 | **Partly fixed** | `no_store` is applied to `/login`, `/logout`, `/register`, `/verify`, `/forgot-password` and `/reset-password` (`admin/src/lib.rs:133-139`). The error renderer keeps it (`inertia/middleware.rs:115-128`). | No default `no-store` for other dynamic responses, as the seventh review suggested. |
| X10 | **Fixed (traced)** | The handler holds `Weak<Inner>` (`notifier.rs:328-333`, `:508-525`). No other cycle: `GateFlows` → `Governance` holds no mail service, and the commit hook holds plugins weakly (`plugins.rs:1819-1825`). `MailPrune` runs hourly, and the pending prune runs whether sign-up is open or not (`jobs.rs:635-647`). Suppressions are not pruned. Pruning deliveries after 30 days does not weaken idempotency for jobs that can still run (max 8 attempts, capped backoff). | Y6 (windows longer than 24 h). |
| X11 | **Fixed (traced)** | `mail.rs:89-105`: a non-string password gets a fixed message, and every other serde message has its quoted values blanked. | Two guards, each sufficient for the integer case: the X11 test cannot tell if one is removed (like W2). |
| X12 | **Fixed (traced)** | Production refuses the published key (`settings.rs:1288-1312`). The compose files require `CORLITH_E2E_LEDGER_KEY` and carry "TEST ONLY" banners. | The xtask key comes from `RandomState`. It is not a cryptographic RNG, which is acceptable for a throwaway stack. |
| X13 | **Fixed (traced)** | `adoption_pending` is set at open when the ledger has entries, none authentic under the key, and it verifies against the anchor (`manager.rs:1078-1083`; `state.rs:1407-1413`). Meanwhile: plugins are held with no suspension recorded (`:1127-1133`, `:1204`); missing revocations are not appended (`:1212-1219`); no persist at open (`:1259-1266`); `append` refuses (`:1462-1464`); `persist` drops revocation entries and writes back the row's ledger part (`:1415-1437`); promotions are skipped (`:3313-3316`). Adoption reopens the manager inside the gate transaction, so missing revocations are appended under the lock and commit with the adoption; on failure it rebuilds (`governance/plugins.rs:1476-1506`). **Can pending mode be used to avoid recording?** Reaching it requires a ledger with no authentic entry that verifies against the anchor. On a keyed site that means rewriting the whole ledger with no anchor configured; production then refuses to start unless overridden (W10). While pending nothing runs and nothing installs. Revocations persist in the row and are appended after adoption. A revocation entry rejected at adoption is re-appended from the row, so revocations stay sticky. | No test takes a *revocation* during pending through to adoption (only a disable: `plugin/tests/review7.rs:248`). |
| X14 | **Fixed (traced)** | `install_recorded` returns the refusal as `Ok(Err)`. The kernel records `plugin.install_refused` and commits (`governance/plugins.rs:326-372`). `promote_soaked` continues past a refusal inside `maintain`'s committed transaction (`manager.rs:3340-3360`). | — |
| X15 | **Fixed (traced)** | `disable` stores `last_enforced = stub_material` when in force (`manager.rs:2951-2958`). `stub_restrictions` includes it (`state.rs:420-435`). Upgrades keep it, and `candidate_removals` lists it for disabled plugins (`manager.rs:4020-4040`). A plugin held by `suspend` stays in force (`:5018-5030`), so retention cannot drop its restrictions unseen: upgrades that remove restrictions stage. | — |
| W7 | **Fixed for rename, delete, field delete and import (traced)** | Refusal while running, a note while dormant: `bundle_rename.rs:72-88`, `access.rs:555-628` and `:660-700`, `governance/plugins.rs:1524-1594`, `governance/mod.rs:2231-2243`. Type-level dormant hooks now warn (`plugins.rs:944-969`). | Y10: `reject` clears notes when the plugin is in force (`manager.rs:2786-2789`). |
| W9 | **Fixed (traced)** | `precompile_trusted` skips packages `compile_is_budgeted` says are foreign (`plugins.rs:1040-1062`; `manager.rs:1444-1447`, `:5161-5177`). It runs only for plugin administrators (`governance/plugins.rs:316-321`). | — |
| W2/W4 tests | Written, not run | `plugin/tests/review7.rs:364` (W4 reject), `:436` and `:477` (one test per W2 guard). | Run with the mutations below. |
| Gated opens | **Fixed (traced)** | `open_gated` (`plugins.rs:507-541`) commits only if something was written. The request path opens without writes and drops a manager that needed one (`:660-666`, `:709-768`). Lock order: `in_gate` takes lifecycle *after* the gate, and `refresh()` takes the gate *after* lifecycle. But every gate holder that enters `in_gate` obtains the gate through `lock_gate`, which refreshes first and re-checks the revision under the lock (`:881-893`; `access.rs:565`, `:649`; `bundle_rename.rs:54`; `governance/plugins.rs:144`). So no holder waits on lifecycle while another task holds lifecycle and waits on the gate. **No deadlock found (traced).** | One path still appends outside the gate (Y11). |

### Residuals recorded by the fix agent

- **(a) Probation rollback appends outside the gate.** Severity **Low** (Y11).
  - `PluginManager::list` runs `enforce_probation`. The kernel calls it under `lock_gate` *before* joining the store: `import_config` → `check_plugin_settings(ctx, …, &ctx.plugins.manager().list())` (`governance/mod.rs:2205`).
  - On SQLite the gate holds the single writer, so that append waits out the busy timeout and fails (suspected). The error is logged.
  - On Postgres a concurrent gated append computes `prev`/`seq` from a stale read. The table's retry then inserts at a new position with stale internal links. W2's guards report this as tampering, and the plugins are held.
  - It is an availability problem, not a trust problem: the counter `ledger_appends_outside_gate` shows it. The fix is to make `enforce_probation` a gated step (`maintain` already is) and never run it from listings.
- **(b) Stale in-memory pin after a middle row is removed.** Severity **Low** (Y12).
  - The ledger key exists to defend against someone who can write the database. That attacker can delete a rotation entry. Replay keeps the earlier pin, so a release signed by the *rotated-away* key installs, held for review, without a publisher-change mark.
  - The administrator does see "tampering, needs review", which limits the impact. But the review screen omits the one fact that matters.
  - Fix: after any gap, treat the pin of every id whose entries follow the gap as unknown. Any install then counts as a publisher change, needing full authority and an itemised acknowledgement. Or refuse installs of those ids until the ledger verifies.

## New findings

### Y1 (Medium-Low, suspected). The X2 overflow can be kept full cheaply, so resets past the buckets can still be denied.

- **Where:**
  - `waiting()` counts `pending` and `running` jobs of the overflow type (`delivery.rs:585-601`), including jobs waiting out a retry backoff (`JobError::Retry`, 10 s, 20 s, 40 s…) or a `Defer` from the send budget (`delivery.rs:646-648`; `notifier.rs:441-453` releases the effect and returns the error).
  - All mail jobs share one `mail` queue and its workers.
  - Every request job takes the authority gate's lock.
- **Attack 1 (sign-up overflow, cheap).**
  1. Push requests past the buckets: one client's `per_client` (20), or fill the ceiling from about 10 networks.
  2. Send sign-up requests for fresh addresses at a domain whose DNS the attacker controls, made to time out. A relay that checks recipient domains answers 4xx, so each job retries.
  3. Each address may be asked about once an hour; local parts are free. Each job stays pending for about 70 s plus SMTP latency, until the per-address budget of 3 per hour ends it.
  4. About 45 requests a minute keep the 50 places full. Every sign-up routed past the buckets is then answered "retry in 30 s" for as long as the attacker continues.
- **Attack 2 (reset overflow).**
  - The same needs *active* accounts at such addresses: about 2,600 accounts for one hour, so it is expensive.
  - Alternatively, a sustained flood at the worker's speed. The gate lock serialises the jobs, so a single client sending a few hundred requests a second suffices, once the ceiling is full.
  - Slow sign-up jobs can also occupy the shared mail workers, delaying every reset mail, including those admitted within the buckets.
- **Fix at the invariant** ("what one client or network does cannot keep another user's first reset of the hour waiting"):
  - count only jobs not yet attempted, and move a retried overflow job out of the counted type;
  - give each client or network a share of the overflow, as the seventh review proposed for the reserve;
  - give account requests, or at least resets, their own worker lane;
  - exploit test: overflow jobs that fail transiently, and a flood that continues *while* the user asks.

### Y2 (Low, suspected). The overflow refusal makes queue occupancy observable, and job duration depends on the account.

- **Where:** `delivery.rs:405-412` answers `Throttled { 30 s }` exactly when 50 overflow jobs wait. For a reset, an active and confirmed account costs a token transaction, an audit row and an SMTP send. Other addresses cost a lookup.
- **Probe:**
  1. Get past the buckets.
  2. Submit the victim plus 49 throwaway addresses, wait for the throwaway jobs to drain, and refill 49.
  3. A probe with a fresh address is refused while the victim's job is still sending.
- **Cost:** one sample per victim address per hour (the recipient allowance), with timing noise, and the victim receives a reset mail per sample. So this is weak, but it is the only remaining signal tied to account existence that I found.
- **Fix:** make overflow refusals independent of job duration. For example, admit against a short sliding count of *admissions* rather than of unfinished jobs.

### Y3 (Low, traced). Trusted internal ranges of any width let hosts inside them choose their client address.

- **Where:**
  - `settings.rs:86-95` and `:184-189`: any range inside an internal block is accepted, including `10.0.0.0/8`, `172.16.0.0/12` and `fc00::/7`, with no opt-in.
  - `client.rs:46-55` returns the first *untrusted* hop from the right.
- **Attack:** a host anywhere in the trusted range connects directly, or through the proxy, and sends `X-Forwarded-For: 203.0.113.9`. That public hop is untrusted, so it becomes the client. Every connection can pick a new value.
- **Who:** another tenant or pod on a shared cluster network, the usual place where operators write `10.0.0.0/8`. That defeats per-client login throttling and mail admission for them, as in X6.
- **Fix:** accept only narrow internal ranges by default, for example ≤ /16 for IPv4 and ≤ /56 for IPv6. Wider ones need an explicit setting, and the docs should say plainly that everything in a trusted range is trusted as a proxy.

### Y4 (Low, traced; wiring precondition for corlith-text). `SafeHtml` is safe only as element content.

- **Where:** `sanitise.rs:26-37`, and the README's instruction "Templates output only `SafeHtml` unescaped". Sanitised markup contains unescaped `"` (attribute delimiters), and author text inside allowed attributes (`title`, `alt`) is escaped only for a *double-quoted attribute of the inner element*.
- **Attack:** a template that places a `SafeHtml` inside an attribute, such as `<meta content="{{ teaser }}">` or `<div title="{{ body }}">`, with the value marked safe. Rendered body `<p title=" onmouseover=alert(1) x">a</p>` then gives `<div title="<p title=" onmouseover=alert(1) x">…`: the outer element gains an event handler.
- The same applies to `<title>`, `<textarea>`, `<script>` and JSON-in-script contexts.
- **Fix:** expose `SafeHtml` to templates through one helper usable only in element content. For example, a minijinja function that returns safe markup, with the engine's attribute/script contexts refusing it, or a lint over templates. For teasers in meta tags, offer `plain_text()`, which is escaped by default. Add this to the README's wiring list.

### Y5 (Low, traced; media precondition). Three self-registered accounts hold every signed-in upload slot.

- **Where:** `corlith-media/src/work.rs:60-71` and `:262-284`. `users` is one global class capped at `running − 1` (default 3), with `per_requester = 1`.
- **Effect:** once sign-up is open (X1 makes that viable), three cheap accounts, each with one slow upload within the deadline, make every signed-in upload answer `409 busy` for as long as they repeat. Anonymous uploads are capped separately (F10a holds for them).
- **Fix:**
  - per-account limits plus a per-network cap on the users class;
  - a separate class or reserved slot for trusted roles, not self-registered ones;
  - key anonymous uploads by the kernel's resolved client address, not the peer.

### Y6 (Info, traced). Counter pruning resets admission budgets early when the window is longer than 24 h.

- **Where:** `kernel/src/jobs.rs:89` and `:639` delete rate rows whose `window_start` is more than 24 h old. `mail.admission_window_secs` has no upper bound (`mail/src/settings.rs:74`; `admission.rs` `validate`).
- **Effect:** with a window over a day, a client's or network's count disappears mid-window.
- **Fix:** retention of at least `max(window, 1 h)`, or cap the window at 24 h in validation.

### Y7 (Info, suspected). The hashing semaphore has no queue bound or timeout.

- **Where:** `password.rs:140-161`. Waiters queue in FIFO order without limit.
- **Effect:** a login flood from many addresses (each within its own per-IP budget) holds every legitimate password check, step-up and password change behind it. Memory is bounded now, latency is not.
- **Fix:** a short bounded wait that answers "busy". The seventh review proposed this too.

### Y8 (Info, traced). Placeholder usernames have a shape anyone can take.

- `pending-<32 hex>` passes `check_username` (`account.rs:929`). An account can choose `pending-0190…` at verification, or an administrator can create one. It then looks like an unconfirmed sign-up in the people list.
- Collisions with real placeholders are infeasible (74 random bits), and the check at verification catches them anyway.
- The UUIDv7 in the placeholder shows the sign-up time to administrators only.
- **Fix:** reserve the `pending-` prefix in `check_username` for everything but `insert_pending`.

### Y9 (Info). Each admitted sign-up writes a hash-chained audit row.

- `user.sign_up`, `user.verification_link` and `user.reset_link` (`governance/mod.rs:2056-2076`).
- With sign-up open, an attacker within the buckets adds about 2,000 or more rows per hour per class, with no pruning or aggregation of these actions.
- **Fix:** a retention or aggregation rule for self-service audit actions, or count them per window.

### Y10 (Low, suspected). `reject` drops structure notes that concern a staged candidate.

- **Where:** `manager.rs:2786-2789` clears `structure_notes` when the plugin is in force.
- **How notes arise:** a running plugin with a staged candidate that restricts a bundle at type level gets a note when a field of that bundle is deleted (`dormant_concerns` marks it `Staged`, `:4093-4140`).
- **Attack:** a limited `plugin.administer` actor rejects the candidate (the note is cleared) and stages the same release again. Approving it then lists no removed restrictions, so the limited actor can approve alone. The structure change it binds to is never acknowledged.
- **Fix:** keep notes on the candidate (`StagedCandidate`), or keep them until an approval acknowledges them.

### Y11 (Low, suspected) and Y12 (Low, traced): the two recorded residuals; see "Residuals recorded by the fix agent" above.

### Y13 (Info, traced). Rich-format images.

- The `rich` and `markdown` formats allow `img[src|srcset]` with any http(s) or relative URL, and `width`/`height` up to 999,999 (`policy.rs:494`, `:526-538`).
- Consequences:
  - every viewer's IP address and the page URL (via `Referer`) go to third-party hosts;
  - relative `src` sends GET requests to the site's own endpoints with the viewer's cookies;
  - an `<a>` around a huge image turns the whole page into one link.
- **Fix:** force `referrerpolicy="no-referrer"` on images, cap `width`/`height`, and optionally restrict image URLs to the media origin.

## Part B — `crates/corlith-text`

Read in full: `sanitise.rs`, `dom.rs`, `policy.rs`, `url.rs`, `format.rs`, `filters/*`, `extract.rs`, `limits.rs`, and the XSS corpus list.

### Can another crate build `SafeHtml` without sanitising? No (traced).

- The tuple field is private.
- Constructors: `escape()` (`sanitise.rs:85-87`), `Sanitiser::settle` (`:156`), `Default` (empty).
- No `From`, no `FromStr`, no `Deserialize` (only `Serialize`), no `DerefMut`, no `as_mut`. `Clone` copies an immutable value.
- `Sanitiser` has private fields and only `new`, which validates the policy and limits. `CompiledFormat` is built only through `compile`, which validates.
- `restore()` and `summary()` sanitise again.
- Filters return `String`, so the sanitiser always runs last (`format.rs:234-256`).
- There are no test-only exports.

### Script, URLs, CSS, clobbering: none found (traced).

- **Elements.** The universe (`policy.rs:23-89`) has no scriptable, form, embed, raw-text or RCDATA element. Everything else is either dropped with its subtree (`:102-139`: script, style, svg, math, template, noscript, xmp, plaintext, textarea, title, iframe, noembed, noframes, select, option…) or unwrapped, which keeps only its children.
  - Unwrapped raw-text content becomes text nodes, which the serializer escapes because the new parent is never raw text.
  - Non-HTML namespaces are dropped whole (`sanitise.rs:181-184`). That removes namespace confusion (`<math><mtext>…<mglyph><style>`) at the root.
- **Attributes.** There are no `on*`, `style`, `name`, `form*`, `action`, `srcdoc` or `background` attributes. Namespaced and prefixed attributes are dropped (`policy.rs:413-415`). `rel` is forced on `a`. Only `target="_blank"` survives, and only when allowed.
- **URLs** (`url.rs:15-42`): whitespace and C0 trimming and tab/newline removal match the WHATWG URL parser. Any `scheme:` must be syntactically valid and on the list (http, https, mailto, tel). A malformed scheme part is refused. `\` counts as a delimiter. Entities are already decoded by the parser.
  - `srcset` is rebuilt candidate by candidate, refusing commas inside URLs and odd descriptors.
  - Protocol-relative `//host` is kept under `allow_relative`. That is harmless for http(s) but worth knowing.
- **CSS:** neither `style` element nor attribute exists in the universe. `class` is allow-listed per element (`policy.rs:441-450`), and none is allowed by default.
  - If administrators add site classes (Tailwind `fixed inset-0 z-50`), authors can overlay the page: Info, documentation.
- **DOM clobbering:** `id` only on headings, always `<prefix>-<[a-z0-9-]+>` (`:452-459`). That is never a valid identifier, and the frontend has no `text-` ids (grep).

### Mutation-XSS classes

| Class | Status |
|---|---|
| Namespace confusion (SVG/MathML) | Foreign elements dropped with their subtrees; output contains no foreign content and no raw-text element, so re-parsing cannot enter one (traced). |
| `<noscript>` and the scripting flag | `ParseOpts::default()` has scripting enabled, as browsers with JS do. `noscript` is dropped either way. With JS disabled nothing runs (traced). |
| `<template>` | Contents are kept as the element's children (`dom.rs:702-706`) and dropped with it (traced). |
| Foster parenting | Handled by the parser. The fixed point re-parses the output, and the policy must allow the implied table parts (`policy.rs:149-160`, `:390-398`) (traced). |
| `<pre>`/`<listing>`/`<textarea>` leading newline | The serializer writes the extra newline (`dom.rs:535-545`). `listing` and `textarea` never reach output. I did not confirm whether html5ever 0.40's own serializer already adds one; if it did, `<pre>` with a leading blank line would grow each round and return `Unstable`. The unit test `dom.rs:851-858` covers this, so it should be run. |
| `<plaintext>` | Dropped; the rest of the input is swallowed into it and lost (availability for that input only). |
| Backticks or `<` in attribute values | Always double-quoted; `"` and `&` escaped; backticks are inert in current browsers (traced). |
| Context mismatch | The fixed point is checked as a `div` fragment. Placing the output in another element context changes structure, not scripting (no raw-text or foreign elements in output). Placing it in an attribute or RCDATA context is **unsafe** (Y4). |

### Fixed point, limits and availability

- **Fixed point** (`sanitise.rs:146-161`): the output must clean *and* re-parse to itself, in at most 4 rounds.
  - Benign markup that needs extra rounds comes from unwrapping scope-boundary elements: `marquee` → nested `<p>`, unwrapped `table` → nested `<a>`, nested headings. By my reading each settles by round 3, because one parse repairs all such nesting at once.
  - I found no benign input that ends `Unstable`. Fuzzing should assert "valid UTF-8 input with only universe elements never ends `Unstable`".
- **Limits:**
  - Input and output byte limits.
  - Element and depth budgets are checked per 512-byte chunk, so the overshoot within a chunk is bounded by the depth limit. The reconstruction of active formatting elements nests, so it trips the depth limit quickly.
  - Ceilings (`limits.rs:33-38`).
  - Super-linear spots: `skipped()` in auto-link is O(text nodes × depth), and nested-heading `text_content` is O(depth × size). Both are bounded by the limits.
  - `restore()` checks only the output size (2 MiB by default).
  - `escape()` has no size limit, but is linear.
- **Filters:**
  - Auto-link works on the tree, skips `a`, code and raw-text ancestors, and is linear.
  - Heading ids are numbered in amortised linear time.
  - Line breaks are text-based and inject only `<p>`/`<br>` before the sanitiser.
  - Markdown escapes raw HTML by default, enables no wiki links, and leaves URLs to the sanitiser.

### Recommendation on wiring

**Conditional go**, after:

1. The `corlith-text` tests and both fuzz targets run for a meaningful time (they are not in CI; ROADMAP).
2. Y4: a single safe-output helper restricted to element content, with `plain_text()`, `toc()` titles and labels always escaped.
3. A CSP without inline script on every page that shows rendered text, so a sanitiser bug is not exploitable on its own.
4. A decision on Y13 (images).
5. Formats loaded with `compile` and refused at start-up when invalid; per-format permission checked on save (README items 3–4).

Choosing raw html5ever over `ammonia` is defensible: the hard parts (tokeniser, tree builder, serializer) are html5ever's, and the risky features ammonia's advisories concern (SVG, MathML, CSS) are excluded here. The cost is that this allow-list walk is new code with no outside users. That is why the fuzzing must run before wiring.

## Part C — `crates/corlith-media` (unchanged since `af1337e`)

| Property | Verdict | Evidence |
|---|---|---|
| Content sniffing | **Holds (traced)** | Strict magic numbers (`sniff.rs:199-250`). Executables, Office macro containers, wasm and scripts are refused. Text-like content with HTML/XML/script markers in the sniffed prefix is refused (`:149-192`). SVG is recognised only as SVG. Upload requires the sniffed type to be allowed by the policy, the declared type to match, and the extension to match (`upload.rs:295-322`). |
| SVG | **Holds (traced, design)** | A namespace-aware XML allow-list: no DTD or entities, PIs, CDATA, foreign namespaces, `script`, `style`, `foreignObject`, `a`, `image`, animation, events, or external `href`. CSS `url()` only to `#id` (`svg.rs:1-60`, `:172-…`). Size, depth and element caps. Nothing is rewritten. SVG is served as an attachment. `<use>` can still reference same-document groups repeatedly: a client-side rendering cost only, since it is never rasterised on the server. |
| Serving headers | **Holds (traced)** | Every response, errors included, carries `nosniff` and `default-src 'none'; sandbox` (`serve.rs:286-302`). Inline only for raster images, audio, video and `text/plain`; everything else is `attachment` (`:310-319`). The `Content-Disposition` filename is ASCII-folded with RFC 5987 encoding, so no CR/LF can appear (`filename.rs`). Private files are `private, no-store` and need a valid expiring signature (`serve.rs:104-122`). Only GET and HEAD. Polyglots stored without normalisation (`strip_metadata = false`) are still served under their sniffed image type with `nosniff`. |
| Storage-path confinement | **Holds (traced)** | Keys are generated, never taken from input (`key.rs`). Segments are `[a-z0-9_.-]` with no leading or trailing dot, at most one dot, and limited count and length (`:73-86`). `path_below` adds one component per segment. On put, the canonicalised parent must stay under the canonical root (`storage/local.rs:57-69`). A Windows-only edge, Info: a style named `con`, `nul`, `aux` or `com1` would produce a device path, and style names are administrator-controlled. |
| F10a (limiter) | **Holds for anonymous uploads (traced)** | `shaped()` keeps anonymous ≤ running − 2 and anonymous + derivatives ≤ running − 1, so at least one slot is never anonymous or derivative work (`work.rs:77-90`). A slot is released only when the blocking job ends (`:318-326`). Residuals: Y5 (signed-in class), counts per process (ROADMAP), and the key is whatever the caller passes, so the kernel must pass the address resolved behind trusted proxies. |
| F10b (deadline) | **Partly holds (traced at design level)** | Cost model admission before decoding and at each step, I/O through a deadline reader, and a scan cap (`image.rs:4-24`, `:239-305`, `:675`, `:822-824`). The watchdog answers at deadline + 100 ms, and the slot stays held (`work.rs:327-346`). Compute inside a codec cannot be interrupted, so the guarantee depends on the per-format nanoseconds-per-pixel figures being upper bounds for *every* input. That is empirical, and checked only by `tests/review4.rs` and `tests/hostile_images.rs`, which are not in CI. |

**Preconditions for wiring uploads:**

| # | Precondition | Holds? |
|---|---|---|
| 1 | F10a/F10b independently re-verified | Partly. By reading as above; the tests have still not been seen to run (see the list below). |
| 2 | A test showing that a page touching media is not cached once media registers access hooks | Does not hold: not written, because media is not wired. The generic V7 rule still applies. |
| 3 | Media's provider name is not reserved | Holds structurally (W8). |
| 4 | The limiter's anonymous key is the kernel's resolved client address, not the bare peer | Does not hold yet (wiring). X6/X7 are now in place, so it can be done; Y3 still applies. |
| 5 | Per-account limits with a network or global cap when sign-up is open | Does not hold (Y5). |
| 6 | Upload pages that carry secrets reuse `token_page`; media URLs never carry account tokens | Holds by design (signatures are file-scoped). |
| 7 | Fuzz targets and the hostile-image corpus run in CI (ROADMAP) | Does not hold. |
| 8 | `file.scan` classified as a veto hook for plugins (ROADMAP) | Does not hold. |

**Go/no-go on media:**

- **No-go** for anonymous uploads and for uploads by self-registered accounts.
- **Conditional go** for uploads restricted to trusted roles, once items 2, 4, 7 and 8 are done and the tests below run green.

## Answers for the owner

1. **Opening sign-up.**
   - **Go on the design; no-go until the seventh-review tests have run green on all three backends.** They have never run (commit message of `181230d`).
   - X1 is fixed by construction, and X3 and X4 are fixed.
   - The remaining issues are availability (Y1, Y7) and a weak, slow side channel (Y2).
   - Media must not be opened to self-registered accounts (Y5).
2. **Wiring corlith-text.** Conditional go, after the preconditions listed in Part B: run the tests and fuzz targets, Y4's single element-context helper, CSP, and a decision on Y13.
3. **Wiring corlith-media.** No-go for anonymous and self-registered uploaders. Conditional go for trusted roles (Part C).

## Status

| ID | Title | Severity | Status |
|---|---|---|---|
| Y1 | Overflow kept full by deferred or retrying jobs and a shared worker; resets past the buckets can still be denied | Medium-Low | open — suspected |
| Y2 | Overflow occupancy is observable and depends on the account (reset) | Low | open — suspected |
| Y3 | Internal trusted-proxy ranges of any width let hosts in them choose their address | Low | open — traced |
| Y4 | `SafeHtml` is safe only as element content; nothing enforces it | Low (wiring) | open — traced |
| Y5 | Three self-registered accounts hold every signed-in upload slot | Low (wiring) | open — traced |
| Y6 | Counter pruning ignores admission windows longer than 24 h | Info | open — traced |
| Y7 | Hashing semaphore: no queue bound or timeout | Info | open — suspected |
| Y8 | `pending-` placeholder shape not reserved | Info | open — traced |
| Y9 | Unbounded growth of self-service audit rows | Info | open |
| Y10 | `reject` clears structure notes that concern a staged candidate | Low | open — suspected |
| Y11 | Probation rollback append outside the gate (recorded residual), and a SQLite stall under `lock_gate` | Low | open — suspected |
| Y12 | Stale pin after middle-row removal hides a publisher change from review (recorded residual) | Low | open — traced |
| Y13 | Rich-format images: Referer and IP leak, same-origin GETs, page-sized links | Info | open — traced |

## To run when the machine allows

Use a separate target directory, `CARGO_TARGET_DIR=target/agents/review8` (AGENTS.md rule 10), against the compose databases. Run each database-backed test on Postgres, MySQL/MariaDB and SQLite.

**Exploit tests for the seventh-review fixes (never seen to pass):**

```
cargo test -p corlith-auth --test seventh_review
cargo test -p corlith-auth --lib password::tests::x3_hashing_concurrency_is_bounded
cargo test -p corlith-mail --test seventh_review
cargo test -p corlith-kernel --test seventh_review_accounts --test seventh_review_plugins --test authority_writers
cargo test -p corlith-core --test seventh_review
cargo test -p corlith-plugin --test review7
cargo test -p corlith-admin --test seventh_review_plugins --test accounts
cargo test -p corlith-kernel --lib client::tests
cargo test -p xtask x12_the_e2e_ledger_key_is_made_per_run
cargo test --workspace   # the full pipeline the WIP commit did not finish
```

**Mutation checks.** Revert each guard alone, run the named test, confirm it fails, then restore and confirm `git diff` is empty.

- **X2:** in `delivery.rs:405-412`, remove the `waiting(...) >= OVERFLOW_WAITING` refusal → `x2_a_filled_ceiling_and_a_flood_cannot_lock_out_resets` must fail on `most_waiting`.
- **X3, claim:** make `Redeeming::claim` always return `Some` → `x3_concurrent_redemptions_of_one_token_hash_at_most_once`.
- **X3, budgets:** make `admit_redemption` return `Ok(())` at once → `x3_redemption_attempts_are_budgeted_before_hashing`.
- **X3, semaphore:** remove `acquire_owned` in `password.rs:143-147` → `x3_hashing_concurrency_is_bounded`.
- **X5:** delete the https check at `settings.rs:1280-1287` → `x5_production_refuses_a_plain_http_base_url`.
- **X6, range check:** make `too_broad` return `None` → `x6_production_refuses_over_broad_trusted_proxies`.
- **X6, walk:** in `client.rs`, return the left-most trusted hop again → the `client.rs` unit test.
- **X7:** make `proxy_decision` return `Ok(())` → `x7_production_requires_a_proxy_decision_on_every_bind`.
- **X8:** call `users.start_registration` outside the gate in `GateFlows` → `x8_self_service_writes_are_audited_by_the_gate`.
- **X9:** drop `.no_store("/register")` → the `x9_…` test in `admin/tests/accounts.rs`.
- **X10:** capture `requests.inner` strongly in `handler` → `x10_account_requests_are_freed_when_dropped`.
- **X11:** remove the password type check *and*, separately, `redact_values` → `x11_a_mistyped_mail_password_is_never_echoed`. I expect it to fail only when both are removed; if so, add one test per guard.
- **X13:** remove `if self.adoption_pending { return Err(..) }` in `append` and the `!manager.adoption_pending` conditions at open → both `x13_…` tests.
- **X14:** in `governance::plugins::install`, return `Err(refusal.error)` before `lock.record` → `x14_a_release_refused_for_its_dependencies_does_not_keep_its_soak_clock`.
- **X15:** drop `.chain(last_enforced)` from `stub_restrictions` → both `x15_…` tests.
- **W2:** remove each guard of `ledger_problems` alone → `w2_the_copy_guard_alone_…` and `w2_the_position_guard_alone_…`.
- **W4:** remove the soak reset on reject (`manager.rs` near `:2790`) → `w4_rejecting_a_soaking_candidate_resets_its_clock`.
- **W7:** remove the `note_while_dormant` call in `access.rs:607` → `w7_deleting_a_field_is_refused_while_a_restricting_plugin_runs_and_noted_while_it_does_not`.
- **W9:** remove the `compile_is_budgeted` early return → `w9_precompiling_does_not_compile_past_a_foreign_signers_budget`.

**Tests to write first:**

- **Y1:** overflow jobs whose delivery fails transiently (a test transport returning a transient error) keep 50 places for more than a minute; the user's request must not be refused meanwhile.
- **Y1:** the flood continues *between* worker runs.
- **X13:** a revocation taken while adoption waits is in force after the adoption and appears authenticated in the ledger.
- **Y4:** a template-level test that `SafeHtml` in an attribute context is refused or escaped.
- **Y10:** reject, then re-stage, then approve must still list the structure note.

**corlith-text:**

```
cargo test -p corlith-text
cd crates/corlith-text/fuzz && cargo +nightly fuzz run sanitise -- -max_total_time=3600
cd crates/corlith-text/fuzz && cargo +nightly fuzz run render -- -max_total_time=3600
```

Also run `cargo test -p corlith-text --lib dom::tests::preformatted_text_keeps_its_leading_newlines`. It checks whether html5ever's serializer already writes the `<pre>` newline; if it does, the fixed point never settles for `<pre>` with a leading blank line.

**corlith-media:**

```
cargo test -p corlith-media --test review4 --test hostile_images --test serve --test upload --test storage
cd crates/corlith-media/fuzz && cargo +nightly fuzz run sniff -- -max_total_time=1800
cd crates/corlith-media/fuzz && cargo +nightly fuzz run svg -- -max_total_time=1800
cd crates/corlith-media/fuzz && cargo +nightly fuzz run image_metadata -- -max_total_time=1800
```

Run `hostile_images` under a memory limit on Linux, for example `systemd-run --scope -p MemoryMax=1G cargo test -p corlith-media --release --test hostile_images`. Use a release build, to check F10b's cost model against what production runs.

**Frontend and e2e (not run):** `npm --prefix frontend test` and `cargo xtask e2e`, for the changed sign-up and verify pages.
