# Ninth-pass security review — 2026-12-14

**Scope.** Branch `foundation` at `26ab6a7` ("WIP: wire formatted text; eighth-review fixes"), diff `1376cee..26ab6a7`, in three parts:

- **A.** Formatted-text wiring:
  - `crates/corlith-text` changes since `7b7f25c`;
  - the `formatted_text` field type;
  - `crates/corlith-kernel/src/text.rs`;
  - the admin text-format pages and `POST /admin/text/preview`;
  - the content form and the frontend `FormattedText` component;
  - `[text] image_hosts` and the CSP `img-src`.
- **B.** The eighth review's fixes Y1–Y3 and Y6–Y12, and the X9 default cache rule.
- **C.** Anything in the diff that weakens an earlier fix.

**Nature of the review.** Reading and tracing only, against the committed tree. Every file was read with `git show 26ab6a7:<path>`, because other agents were editing the working copy. Nothing was compiled, built or run: no cargo, npm or docker command, and no tests. The reviewer did not write any of this code.

Labels:

- **Traced:** I followed the code path in the source.
- **Suspected:** plausible from the code, but some link was not followed, or it depends on runtime behaviour.
- Comments, docs, test names and the ROADMAP were treated as claims, not evidence.

The commit message says the combined tree was tested only "on a subset of backends". The brief says the full pipeline later went green on all four databases, including the browser test that shows script-bearing text never executes in any format. I did not see that run. "Fixed" below means "fixed by reading".

---

## Summary

- **The server side of formatted text holds (traced).**
  - Every entity write path checks the format permission on `entity.validate`. That covers create, update, revert, values changed by presave and normalise hooks, nested saves (no author), and plugin writes (no author).
  - The check is the last step before the transaction, and the bundle recheck under lock covers a race on the bundle read.
  - The "unchanged value is kept" rule compares exact `{value, format}` pairs against the *same field of the same stored entity*. A user without the permission cannot move rich text across fields or items, cannot copy it into a new item, and cannot change the format name while keeping the text. No whitespace or normalisation slack exists: the only normalisation is `""` → `null`.
  - The render cache is keyed by a digest of the whole format, and output is read back only through `restore()`, which sanitises again. So poisoning the cache, or deleting and recreating a format, yields at most what the current policy allows.
  - `SafeHtml` has lost `Display` and `AsRef`, and serialises as `{"safe_html": …}`.
- **The frontend breaks the JSON-boundary invariant (Z1, Medium, traced).** This is the main finding.
  - `FieldValue` renders *any* value of a `formatted_text` field that is shaped `{"safe_html": "…"}` through `dangerouslySetInnerHTML`. It does this whenever the server sent no rendered entry for that field.
  - The server sends none when the loaded field value is not valid `{value, format}`.
  - A sandboxed plugin holding `entity:write:<type>` can rewrite field values in its `entity.load` reply without any validation. So such a plugin can put unsanitised markup on the public entity page, server-side rendered (SSR) included.
  - The production CSP (`script-src 'self'`, no inline) stops script execution. Markup injection remains: phishing forms and links, DOM clobbering, and (suspected) `<meta http-equiv=refresh>` redirects of every visitor.
  - The design deliberately refuses plugins the right to *write* formatted text, yet this path gives them raw HTML.
- **Format governance has per-document blind spots (Z5, Z6, Low).**
  - Widening is judged by comparing one stored document with its replacement. Moving `escape_text` in the filter list is not flagged.
  - A limited `text.administer` actor can delete a format through one import and recreate it through another. The recreation is checked only for `within_basic`, so it can drop escaping and raise limits to the ceiling.
  - Grants of a deleted format are not retired, and they revive when a format of that name is recreated.
  - Permission declarations are re-synced only on the instance that made the change.
- **Availability after the page cache (Z7, Low, suspected).**
  - Rendered text is computed after the page cache, on every anonymous hit.
  - A cache hit still costs a full sanitiser pass, run synchronously on the async executor.
- **Eighth-review fixes.**
  - Y2, Y3, Y6, Y8, Y10 and Y12 are fixed (traced).
  - X9's default rule is sound.
  - Three fixes moved the problem rather than removing it:
    - **Y1 → Z2.** A fixed global overflow of 60 per minute is filled by six networks. Denying resets past the buckets is now *cheaper* than the eighth review's Attack 2.
    - **Y7 → Z4.** "Busy" bounds latency, not denial. Token redemptions answered busy still burn the token's budget.
    - **Y11 → Z3.** Taking probation enforcement out of listings means web-only processes never record a failed probation.
  - Y9 can be gamed so that real `user.reset_link` records are only counted, without account ids (Z8).

## Part A — formatted text: verdicts

| Question | Verdict | Evidence |
|---|---|---|
| Write paths without the check | **None found (traced)** | `EntityAccess::create/update/revert` wrap the operation in `as_author` (`kernel/src/access.rs:888-955`). `entity.validate` runs after presave, `normalize_field` and the field-type checks (`entity/src/service.rs` `prepare`, `validate_hook`). The text handler `validate_payload`/`problem` is at `kernel/src/text.rs:651-754`. The author counts only at `hook_depth() == depth + 1` (`:259-264`), so nested saves started by hook handlers, other tasks, plugin host writes, cascade `set_null` re-saves and every direct `ctx.entities` caller get no author. A new value is then refused (`:731-737`). The bundle the handler reads may differ from the one the entity service used, but `recheck` under the bundle lock turns a removal race into a conflict. |
| "Unchanged is kept" abuse | **Holds (traced); Info residuals** | `stored.contains(text)` (`text.rs:724`), with `stored` taken from `original.fields[field]` (`:694`). There is no cross-field, cross-entity or create-time reuse. A format-name change counts as a new value. Equality is exact `String` + `MachineName`. Residuals (Z10): an item can be duplicated *within* a multi-valued field, and the revision records the editor as author of text they could not have written. |
| "No author" saves | **Fail closed (traced)** | `text.rs:731-736`. Plugins may keep a stored value but never write a new one. |
| Render paths that skip the sanitiser | **Server: none (traced). Frontend: Z1** | `render` → `try_render` → `restore` (`text.rs:529-569`). On error the text is escaped (`:534`). Teasers re-sanitise (`summary`, `format.rs`). Titles and meta tags use `entity.title` and the site name as text (`Site/Entity.tsx`, `Site/Home.tsx`). Preview returns `SafeHtml` as JSON (`admin/src/text_formats.rs`). Audit and revision pages show format documents and field JSON as text, and do not use `FieldValue`. The one sink, `FormattedText.tsx:23`, is reached from `FieldValue.tsx:24-27` with *stored* values (Z1). |
| `SafeHtml` across JSON / prop confusion | **Broken (Z1, traced)** | `isSafeHtml` is a shape test (`FormattedText.tsx:5-13`). Page props override shared props, so `page.props` plugins cannot inject `formatted`/`teasers` (`http/src/inertia/mod.rs:50`, `kernel/src/shared.rs`). `teasers`, `formatted`, `text_formats` and the preview answer are always server-built. Values in a `json` field never reach the sink, because the `field_type` is checked first. The `entity.load` reply is not validated (`entity/src/service.rs:764`; `plugin/src/hook_policy.rs:292-303` freezes identity, status and owner only). |
| Cache poisoning | **None found (traced)** | Key `name:version:digest(RENDERER_REVISION, whole format JSON, filter revisions)` plus sha256 of the text (`format.rs` `cache_key`; `text.rs:541-545`). A format deleted and recreated with the same name and version but a different configuration gets a different key. `restore()` re-sanitises with the current policy, so a forged entry yields at most what the policy allows. The cost of `restore()` is Z7. |
| Widening rule | **Partly sound (Z5)** | `TextFormat::widening` (`format.rs:169-203`) and `Policy::widening` (`policy.rs`) cover elements, attributes, schemes, classes, link flags, heading ids, image hosts and size, limits, removing `escape_text`, Markdown raw HTML and added filters. Not covered: filter *order*, and delete-then-recreate through import (only `within_basic` is checked, `text.rs:985`). `within_basic` is `widening(basic).is_empty()`, which is monotone, so narrowing never makes a format restricted. |
| Permission lifecycle | **Z5, Z6** | Deleted formats' grants are not retired (`governance/mod.rs` `import_config` retires bundle grants only). `sync_permissions` runs only at start and in `after_change` on the changing instance (`text.rs:397-408`, `:945-961`). `table()` recompiles on other instances without re-declaring (`:459-479`). |
| Preview endpoint | **Holds (traced)** | It is a `POST`. The global CSRF layer has no exemption (grep). It needs `admin.access` plus the format's permission before the limiter (`text.rs:620-646`). Rate limit: 10 burst, then one per 2 s, per account *per process*, so N instances allow N times that (Info). Errors name limits, never the text. Its use as a sanitiser oracle is fine. |
| CSP | **Holds (traced)** | Applied to every response without its own CSP, errors and SSR included (`http/src/security.rs` `headers`). Production policy: `script-src 'self'; style-src 'self'`, no inline. Image hosts are filtered to `[A-Za-z0-9.:-]` and also checked by `text::plan` at start, so header injection is impossible. Plugin assets never serve JS or CSS (`plugin/src/assets.rs`), so no same-origin script gadget exists for Z1. |
| Image rules | **Hold (traced); Info Z9** | `image_url_allowed` (`policy.rs:586-607`). The input is the cleaned URL (tabs and newlines removed, entities decoded, scheme lowercased). `//host` and `\\host` in any mix are refused. `https://` must match a listed host exactly, after lower-casing and with no `@`, so `:443`, a trailing dot, full-width dots and percent-encoding are all refused (conservative). `srcset` is checked per candidate. `loading` and `referrerpolicy` are forced, and sizes are capped. Residual: any same-site relative path is allowed (Z9). |

## Part B — eighth-review fixes: verdicts

| ID | Verdict | Evidence | Remains |
|---|---|---|---|
| Y1 | **Partly fixed; regression in cost (Z2)** | Admission counts only: `overflow_bucket` 60/min per class and `overflow_shares` 10/min per client and per network (`mail/src/admission.rs:60-64`, `:189-219`). Charged together with the recipient allowance (`delivery.rs:411-424`). Slow, retrying or deferred jobs no longer hold places, so the slow-job vector is **closed (traced)**. Resets go to their own lane `mail_resets` (`notifier.rs:389-402`). That queue is in the defaults, and the figment merge keeps defaults when an operator names other queues (`core/src/settings.rs:833-845`, test `:1712-1719`), so a worker process always serves it. **No worker at all means silent loss**, as for every mail: the request path answers the same generic notice. | Z2: six networks fill the global 60/min. The lane has concurrency 1 per process, so one slow relay transaction (up to `mail.timeout_secs` = 60 s) holds every reset in that process (suspected). Targeted starvation of one address: unchanged from the eighth review (the attacker's request mails the victim a valid link). **Not a lockout (traced).** |
| Y2 | **Fixed (traced)** | No `waiting()` count. Every refusal depends only on admission counters. The share rows are touched at cost 0 by every request (`delivery.rs:393-398`). The separate lane adds no signal visible to the requester: the request path only enqueues. | — |
| Y3 | **Fixed (traced)** | `too_broad` refuses internal ranges wider than /16 or /56 unless `trust_wide_internal_proxy_ranges` is set. Loopback is exempt (`settings.rs:191-217`). | A /16 is still 65,536 hosts (documented). |
| Y6 | **Fixed (traced)** | `prune` keeps at least `max(caller, longest admission window, 1 h)` (`delivery.rs:487-492`). | — |
| Y7 | **Partly fixed (Z4)** | `tokio::time::timeout(max_wait = 5 s)` around `acquire_owned` (`password.rs:205-215`). Login and step-up answer "busy" as `Throttled(5 s)` and `forget` the attempt row (`user.rs:470-478`, `:1212-1228`). **Deleting the row is not a throttle bypass (traced):** only attempts that never computed are forgotten. Every computed guess stays counted, and an IP has at most its budget of attempts admitted at once. Known and unknown accounts answer alike (`dummy_verify` now returns the same "busy"). | Denial is not bounded: the IP bucket is a /64 (`throttle.rs` `ip_bucket`), so a single /48 gives 65,536 budgets, enough to keep the permits busy for hours. Token redemptions that time out are *not* forgotten (Z4). |
| Y8 | **Fixed (traced)** | `check_username` refuses the `pending-` prefix in any case. `update` allows only the account's own unchanged placeholder (`user.rs:763-775`, `:1366-1403`). | — |
| Y9 | **Partly fixed (Z8)** | The first 100 records per action, process and hour are written one by one. The rest are counted and written as one `user.self_service_summary` row through `lock.record`, so the **hash chain covers it (traced)** (`governance/mod.rs:737-784`, `:2110-2189`). | Z8: an attacker can push the real `user.reset_link` records of victims into the count. Counts are lost on a process stop (documented). |
| Y10 | **Fixed (traced)** | `reject` no longer clears `structure_notes` (`manager.rs:2841-2846`). | — |
| Y11 | **Fixed for the reported fault (traced); new window (Z3)** | `list()` no longer calls `enforce_probation` (`manager.rs:3570-3578`), so a listing under `lock_gate` never writes outside the gate. Enforcement happens in `maintain` (`governance/plugins.rs:1162`) and in lifecycle changes. A revertible rollback is in force in memory at once (`manager.rs:2341-2386`). Tripped probations are retained by `retain(is_pending)`, because `tripped()` counts as pending (`invoker.rs:618-620`). | Z3: probations live in one process's memory, but `PluginMaintenance` is a scheduled job that fires once per tick on *some* worker (`kernel/src/jobs.rs:600-606`). |
| Y12 | **Fixed (traced, with one dependency)** | `pin_doubt` is set when `verify_ledger` fails. Exceptions are only ids pinned *after* the highest index `ledger_problems` reports, or none when it reports nothing (`state.rs:1108-1128`). Doubtful ids always count as publisher changes in install, staging, activation and compile budgeting (`manager.rs:1455-1495`, `:1925`, `:1964-2013`, `:3729-3775`). A copied authentic `Pin` moved past the damage is itself a problem position, so it is not an exception. | Soundness depends on `ledger_problems` reporting the position *after* a removed middle row, not before it (suspected; the W2 tests cover this). |
| X9 default | **Fixed (traced)** | `default_cache_control` (`security.rs:45-61`) runs on every response in the outermost layer. With no policy it sets `no-store`. With `Set-Cookie` and no `private`/`no-store` it sets `no-store`. The page cache's `public, max-age` (only for pages with no private context, `cache/src/metadata.rs:400-408`) becomes `no-store` when a cookie is set. That is correct, but it costs shared-cache hits on a first visit. Static and plugin assets keep their policies, and plugin responses are forced `private` (`plugin/src/response.rs`). No sensitive handler sets `public` explicitly (grep). | Info: `formatted`/`teasers` are not covered by the page's tags or max-age. With `cache.page_http_max_age_secs > 0`, browsers and proxies keep text rendered by a format that has since been narrowed for up to that age, and tag purges miss `text.format.*` (Z11). |
| Y4 | **Fixed in Rust (traced); undermined in the frontend (Z1)** | No `Display`/`AsRef`; `compile_fail` doc tests; an object serialisation; one JSX sink with a lint rule. | The object shape is a *type*, not a capability: any JSON in that shape reaching `FieldValue` is trusted. |
| Y13 | **Fixed (traced)** | Hosts, `https` only, no network-path references, lazy loading, `no-referrer`, size cap. | Z9 (relative paths). |

## Part C — earlier fixes weakened?

- **V7 / page cache (sixth review).** Unchanged. Pages whose read hooks have non-reserved subscribers are still not cached. Rendering after the cache adds cost (Z7) but no data leak: rendered text depends only on the format and the cached source.
- **X2 (seventh review).** Replaced by Y1's design. Against a distributed flood it is weaker (Z2).
- **W7 / structure notes.** Strengthened (Y10).
- **Plugin trust: "no plugin can run script or style in the admin origin" (`plugin/src/assets.rs`).** Still true under the production CSP. Z1 gives plugins *markup* on the public site, which no earlier surface allowed.
- **Restricted-permission rules.** Weakened across instances by Z6 (suspected).
- **`RESERVED_NAMES`.** Now includes `text`, so no application module can take the text provider (traced, `kernel/src/module.rs:24-33`).
- **CSRF and CSP.** No exemption or weakening found.

## New findings

### Z1 (Medium, traced). A plugin's `entity.load` reply can put raw HTML on the public entity page.

- **Where:**
  - `frontend/src/components/FieldValue.tsx:24-27`: in `SingleValue`, `if (field.field_type === "formatted_text" && isSafeHtml(value)) return <FormattedText html={value} />`. This runs for whatever value it is given.
  - `FieldValue.tsx:62-68`: `rendered()` falls back to the *stored* value when `formatted[field.name]` is undefined.
  - `kernel/src/text.rs:582-599`: `rendered_fields` inserts an entry only when the field yields at least one valid `{value, format}`. `values()` silently drops anything else (`:768-774`).
  - `entity/src/service.rs:756-766`: `load_round` copies `new.fields` from the hook reply with no field-type validation. `plugin/src/hook_policy.rs:292-303` freezes identity, revision, status and owner only.
- **Attack:**
  1. An installed plugin is granted `entity:write:content` (it needs this to alter `entity.load`).
  2. Its `load` handler replies with `fields.body = {"safe_html": "<form action=/login …>…</form><meta http-equiv=refresh content='0;url=https://evil.example'>"}`. `body` is a single-valued `formatted_text` field.
  3. `Site/Entity` builds `formatted` from the loaded fields, finds no valid value, and omits `body`.
  4. The frontend falls back to the loaded value, `isSafeHtml` accepts it, and it goes through `dangerouslySetInnerHTML`. Under SSR it is in the HTML document itself.
- **What runs:**
  - Production CSP: no script (no inline, and no same-origin JS a plugin can serve).
  - But arbitrary markup: credential-phishing forms (`form-action 'self'` still lets them post to the site's own login, prefilled to mislead), links, DOM clobbering of `id`/`name` globals the bundle reads, and (suspected) a meta refresh that sends every visitor elsewhere.
  - In development mode, the CSP is looser.
- **Why it matters:** formatted text is designed so that plugins *cannot* write new formatted text (`text.rs:731-736`). This path gives them strictly more than that, with no sanitiser at all.
- **Fix at the invariant** ("only server-sanitised output reaches the sink"):
  - The sink must take only values from the server's `formatted`/`teasers`/preview props, never from field values. Remove the `isSafeHtml(value)` branch from `SingleValue`. Have `EntityFields` pass the rendered list explicitly, with a separate code path. For a `formatted_text` field with no rendered entry, show nothing, or the source as text when it has the `{value, format}` shape.
  - On the server, always emit an entry for every `formatted_text` field, with an escaped placeholder for malformed values, so the frontend never needs a fallback.
  - Defence in depth: have `load_round` refuse (or drop) a reply whose field values fail `FieldType::validate_value`, so load hooks are as typed as saves.
  - Test: a load-hook plugin (or a test module that is not reserved) that rewrites a formatted field to `{"safe_html":"<img id=x>"}`. The page must not contain `id="x"`, with SSR on and off.

### Z2 (Medium-Low, traced). Y1's fixed overflow is filled by six networks: denying resets past the buckets is now cheaper.

- **Where:** `admission.rs:60-64` (60 per minute per class, at most 10 per client and 10 per /24 or /48), and `delivery.rs:411-424`.
- **Attack:**
  1. As in the eighth review, the attacker fills the class's global admission ceiling from about 10 networks, so every user's reset is routed past the buckets.
  2. From at least 6 networks the attacker then sends 10 reset requests each at the start of every minute (fixed windows). They use fresh addresses with no account, which cost nothing and may each be asked about once an hour.
  3. Every legitimate reset routed past the buckets is refused "retry within a minute", indefinitely.
- **Cost:**
  - Before: keep 50 *waiting* places full. For resets that needed either a flood faster than the worker (hundreds per second) or about 2,600 active accounts at slow domains.
  - Now: about 1 request per second from 6 to 10 networks. IPv6 /48s are cheap (a tunnel broker hands one out per account), so the network share does not scale with the attacker's cost.
- **Lane (suspected):**
  - `mail_resets` runs at concurrency 1 per process, and the reset job sends through SMTP inline (`notifier.rs:449-460`) with `mail.timeout_secs = 60`.
  - A relay that verifies recipients synchronously lets attacker-controlled accounts (cheap once sign-up is open) hold that single lane for up to 60 s per request.
- **Fix at the invariant** ("what other networks do cannot keep a user's first reset of the hour waiting"):
  - Make the class-wide cap fair rather than fixed. When the overflow is full, still admit a request whose client and network have used none of it this window (a fair share of the active networks). Or count the global cap per network *prefix group* (an IPv6 /32, an IPv4 /16).
  - Raise the lane's default concurrency, or move SMTP delivery of reset links to a `SendMail` job with its own timeout, so the request job never waits on the relay.
  - Exploit test: 6 networks × 10 per minute, sustained, while a seventh network asks once. The seventh must be admitted.

### Z3 (Low, traced). Failed probations on processes that do not run the maintenance job are never recorded.

- **Where:**
  - `manager.rs:3570-3578`: `list()` no longer enforces.
  - `kernel/src/jobs.rs:600-606`: `PluginMaintenance` is a schedule that fires once per tick on one worker.
  - Probations and their trip state are in-memory per process (`manager.rs` `probations`).
- **Effect:**
  - In a deployment where web processes set `jobs.workers = false` (documented in `ARCHITECTURE.md:509-511`), a version that trips its probation on a web process is never recorded there. That lasts until a lifecycle change is made *on that same process*. With several workers, each one waits on average N ticks.
  - Meanwhile:
    1. A revertible rollback exists only in memory. A restart brings the failed version back, without a new probation.
    2. A non-revertible failure (the old version restricted less) is never held. The failing version keeps answering, failing closed on veto hooks, so this is availability rather than trust.
    3. The persisted state disagrees with what runs on other instances.
  - Before this fix, any admin listing on the web process recorded it.
- **Fix:** have each process record its own tripped probations through a gated step:
  - a per-process timer that takes `lock_gate` and calls `enforce_probation` when `probations` contains a tripped entry; or
  - persist the trip itself (a row naming the version) when it trips, and let any `maintain` act on it.
- **Test:** two applications, the worker one and one with `workers = false`; trip the probation on the second; `maintain` on the first must record it.

### Z4 (Low, traced). Busy hashing still burns token-redemption budgets, and denial of logins is unbounded.

- **Where:**
  - `account.rs:384-405` records the redemption attempt.
  - `claim_and_hash` (`:427-434`) returns the "busy" `Conflict` from `hash`, and nothing calls `throttle::forget`. Only `user.rs:475` and `:1223` (login and step-up) do.
- **Attack:**
  1. Saturate the hashing permits with logins from many /64s. One /48 gives 65,536 per-IP budgets (`throttle.rs` `ip_bucket`).
  2. A user redeeming a verification or reset link gets "busy" after 5 s, and each attempt counts against the token's `max_redemptions_per_token` (10 per window) and their IP.
  3. After about 10 retries the link is throttled for the window, while logins answer "busy" for as long as the flood lasts.
- **Fix:**
  - `forget` the redemption attempt on `is_hashing_busy`, as login does, and answer a retry-after.
  - Bound the flood itself: a per-/48 (IPv6) or per-/24 (IPv4) login budget beside the per-/64 one, or one shared budget for unknown-account attempts.
  - Optionally, reserve a permit or two for requests from sessions that are already authenticated (step-up, password change).
- **Test:** saturate the semaphore, then redeem a token 11 times. It must still redeem once permits free.

### Z5 (Low, traced). Widening can be bypassed by filter order and by delete-then-recreate; deleted formats' grants survive.

- **Where:** `format.rs:169-203`, `text.rs:966-992` (`None => !within_basic()`), and `governance/mod.rs` `import_config` (only bundle grants are retired).
- **Attacks** (actor: limited `text.administer`, not full authority):
  1. **Reorder.** Change `[markdown, escape_text]` to `[escape_text, markdown]`. Every filter is still present, so nothing is flagged, but authors now get Markdown links, images and tables up to the policy.
  2. **Delete then recreate.** Import 1 omits `text.format.basic`, which deletes it. Import 2 adds a `basic` that is within basic HTML, but:
     - without `escape_text`;
     - with `limits` at `CEILING` (8 MiB input, 32 MiB output, 500,000 elements);
     - with `auto_link`/`line_breaks` added.
     Only `within_basic` is checked, so it passes. Every stored `basic` text now renders under it, and the authenticated grant still applies, because grants are not retired on delete.
  3. **Revival.** A full administrator later recreating `rich` revives old `text.format.rich.use` grants without seeing them.
- **Bound:** the policy envelope stays at basic HTML for limited actors. The real effects are the loss of escaping that authors relied on, and a render-cost DoS through the ceiling limits (with Z7).
- **Fix:**
  - Judge a new document against the *built-in or last-known* format of that name, or against `plain` for new names, with the full `TextFormat::widening` rather than `within_basic`.
  - Treat a change of filter order as widening unless it is the same list.
  - Retire `text.format.<name>.use` grants when the format is deleted, as for bundles.

### Z6 (Low, suspected). Format permission declarations go stale on other instances.

- **Where:** `text.rs:397-408` (`start`), `:945-961` (`after_change`, only on the instance that changed), `:459-479` (`table()` recompiles without `sync_permissions`), and `governance/mod.rs:480` (`grant_refusal` reads the process's registry).
- **Effect:** after a full administrator widens a format on instance A, which makes it restricted and revokes its anonymous grant there, instance B still declares it unrestricted. On B, a limited role administrator can:
  - grant it to `anonymous`;
  - grant it to `authenticated` without the confirmation;
  - grant it without the full authority restricted permissions need.
  A format created on A has no declared permission on B, so grants fail there (availability).
- **Fix:**
  - Re-declare whenever `table()` sees a new digest.
  - Have the grant rules read restrictedness from the stored format (compiled table) at grant time, under the gate.
  - Run `revoke_forbidden_grants` from the gate-side change, not from the caller's process after the fact.

### Z7 (Low, suspected). Rendered text is computed on every anonymous hit, synchronously on the executor.

- **Where:** `admin/src/site.rs:217`, `:259` (after `pages.render`), and `text.rs:529-569`. A cache *hit* still runs `restore()`, which is at least one html5ever parse, two serialisations, and up to 4 rounds (`sanitise.rs:153-174`). `render` and `summary` are synchronous CPU work inside `async fn`, with no `spawn_blocking`.
- **Effect:**
  - Entity page: cardinality × up to 2 MiB (default `max_output_bytes`) sanitised per anonymous request.
  - Front page: 10 × (restore + truncate + re-sanitise).
  - Before wiring, the page cache made anonymous hits nearly free. Now an anonymous flood multiplies sanitiser work and blocks tokio worker threads, which delays every request in the process.
  - Z5's ceiling limits make it worse.
- **Fix:**
  - Keep restored `SafeHtml` in an in-process LRU keyed by `cache_key:digest`. In memory it never crosses a trust boundary, so it needs no re-sanitising.
  - Run render and restore in `spawn_blocking` behind a small semaphore.
  - Cap the total formatted bytes per page.
  - Measure with the bench in "To run".

### Z8 (Low, traced). Victims' reset-link records can be pushed into the uncounted summary.

- **Where:** `governance/mod.rs:760-783` (`count` per action, per process-hour, cap 100) and `:2115-2140`.
- **Attack:** in the first minutes of each hour, cause 100 `user.reset_link` effects. That takes resets for about 34 self-registered accounts (3 per address per hour), or for 100 real users' addresses within the admission buckets. Every later reset link that hour, including those for the account the attacker is targeting through a compromised mailbox, appears only as a count, with no account id. The same applies to `user.verification_link`.
- **Fix:**
  - Count the cap per *account* (at most k records per account per hour) rather than per action. Or always write link records for existing accounts, and summarise only records for unknown addresses and placeholder accounts.
  - Include up to N account ids in the summary.
  - Persist the counts at each write rather than in memory.

### Z9 (Info, traced). Relative image URLs reach any same-site path.

- **Where:** `policy.rs:586-607`. Any relative path is allowed when `links.allow_relative` is set.
- **Effect:** an author's `<img src="/plugins/x/do?…">` sends a same-site GET with every viewer's cookies. Core routes found no state-changing GET (logout is POST; `/verify` and `/reset-password` are pages). Plugin GET routes are outside this review.
- **Fix:** an `images.paths` prefix list (default: the media mount) for relative image URLs.

### Z10 (Info, traced). Duplication and re-attribution under "unchanged is kept".

- **Duplication:** in a multi-valued field, a user may repeat a stored item up to the field's cardinality (more render cost, Z7).
- **Re-attribution:** the new revision names the editor as its author, although they could not have written that text (`text.rs:724`).
- **Fix:** compare multiset counts per field, and record in the revision who last wrote each formatted value, or note "kept".

### Z11 (Info, traced). HTTP caching and display gaps.

- **Caching.** The `formatted`/`teasers` props carry no `text.format.*` tag and are not covered by the page's `max-age` reasoning. With `cache.page_http_max_age_secs > 0`, text rendered before a format was narrowed stays in browser and proxy caches for that age, and tag-based proxy purges miss it.
- **Display.** `formatted[field.name]` on a plain object resolves inherited keys. A field named `constructor` or `tostring` (both valid machine names) is silently hidden. Use `Object.hasOwn`.

## Go / no-go

1. **Keeping formatted text enabled as wired.**
   - **Conditional go.** The server side is sound by reading, and the sanitiser's CSP backstop holds.
   - **Fix Z1 before** any third-party plugin is granted `entity:write` on an entity type that has `formatted_text` fields. Until then, that grant must be treated as "may inject HTML into public pages".
   - Fix Z5 and Z6 before `text.administer` is delegated to anyone without full authority, or before running more than one instance.
   - Z7 should be measured before a high-traffic launch.
2. **Opening sign-up.**
   - **Go on confidentiality and integrity.** Y2 is closed, and I found no enumeration or takeover path.
   - **No-go on availability until Z2 is fixed**, if account recovery matters for the site. Resets for everyone routed past the buckets can be denied by about 6–10 networks at about 1 request per second.
   - Z4 (busy hashing burns redemption budgets; logins deniable from one IPv6 /48) and Z8 (audit records for resets can be hidden) also become cheaper with open sign-up. Fix Z4's `forget` at minimum.
   - Media must stay closed to self-registered accounts (Y5, unchanged).

## Status

| ID | Title | Severity | Status |
|---|---|---|---|
| Z1 | Plugin `entity.load` reply shaped `{"safe_html"}` rendered raw by `FieldValue` | Medium | open — traced |
| Z2 | Fixed per-minute overflow filled by 6 networks; single-slot reset lane | Medium-Low | open — traced (lane part suspected) |
| Z3 | Failed probations unrecorded on processes not running maintenance | Low | open — traced |
| Z4 | Busy hashing burns redemption budgets; login denial unbounded via IPv6 /48 | Low | open — traced |
| Z5 | Widening bypass by filter order and delete-then-recreate; grants of deleted formats survive | Low | open — traced |
| Z6 | Format permission declarations stale on other instances | Low | open — suspected |
| Z7 | Rendering after the page cache, synchronously, on every anonymous hit | Low | open — suspected (cost) |
| Z8 | Reset-link audit records pushed into the uncounted summary | Low | open — traced |
| Z9 | Relative image URLs reach any same-site path | Info | open — traced |
| Z10 | Duplication and re-attribution under "unchanged is kept" | Info | open — traced |
| Z11 | HTTP cache tags and max-age miss text formats; prototype keys in `formatted` | Info | open — traced |

Eighth-review items: Y2, Y3, Y6, Y8, Y10, Y12 and Y13 fixed (by reading). Y1, Y7 and Y9 partly fixed (see Z2, Z4, Z8). Y11 fixed for its fault, with a new window (Z3). Y4 fixed in Rust and undermined in the frontend (Z1). Y5 unchanged (media not in scope).

## To run when the machine allows

Use a separate target directory, `CARGO_TARGET_DIR=target/agents/review9` (AGENTS.md rule 10), against the compose databases. Run each database-backed test on every backend.

**The fixes in this diff:**

```
cargo test -p corlith-text
cargo test -p corlith-kernel --test text --test eighth_review
cargo test -p corlith-admin --test text_formats --test eighth_review
cargo test -p corlith-mail --test eighth_review
cargo test -p corlith-auth --test eighth_review
cargo test -p corlith-core --test eighth_review
cargo test -p corlith-plugin --test review8
cargo test -p corlith-http --test security
npm --prefix frontend test
npm --prefix frontend run lint
cargo xtask e2e     # includes frontend/e2e/text-formats.spec.ts
cd crates/corlith-text/fuzz && cargo +nightly fuzz run sanitise -- -max_total_time=3600
cd crates/corlith-text/fuzz && cargo +nightly fuzz run render -- -max_total_time=3600
```

**Mutation checks.** Revert each guard alone, confirm the named test fails, then restore and confirm `git diff` is empty.

- **Format permission:** make `may_use` return `true` → `saving_needs_the_formats_permission_on_create_update_and_revert`.
- **Unchanged rule:** replace `stored.contains(text)` with `false`. Editing another field of an item in a format the user may not use must then fail.
- **No author:** make `current_author()` ignore the depth check. The nested-save test in `kernel/tests/text.rs` must fail.
- **Restore:** make `try_render` return the cached bytes without `restore` → `rendered_text_is_cached_by_cache_key_and_read_back_only_through_restore`.
- **Widening:** remove the `authority != Authority::Full` refusal in `save_format`, and separately make `check_import` return `Ok(())` → the admin and kernel widening tests.
- **Y1:** remove `plan.shares` from the charged list → `y1_…`.
- **Y7:** remove `throttle::forget` in `login` → the auth `y7_…` test.
- **Y8:** remove the reserved-prefix check → `sign_up_addresses_and_placeholders`.
- **Y9:** set `SELF_SERVICE_AUDIT_PER_HOUR` to `u64::MAX` → the kernel `y9_…` test.
- **Y11:** call `enforce_probation` from `list()` again → `review8` Y11 test.
- **Y12:** make `pin_doubtful` return `false` → `review8` Y12 test.
- **X9:** remove the `default_cache_control` call → `x9_dynamic_responses_default_to_no_store_and_cookies_are_never_shared`.
- **Image hosts:** remove the network-path check in `image_url_allowed` → `images_come_from_the_site_or_listed_https_hosts`.

**Tests to write first (exploit tests for the new findings):**

- **Z1:** a test module or plugin whose `entity.load` sets a `formatted_text` field to `{"safe_html":"<img id=pwn>"}`. Fetch `/content/<id>` with SSR on and off, and assert that `id="pwn"` is absent. Add a frontend unit test that `FieldValue` with a stored `{safe_html}` value renders no element from it.
- **Z2:** 6 clients on 6 networks × 10 reset requests per minute, sustained across window boundaries, while a client on a seventh network asks once. It must be admitted.
- **Z3:** two applications, `workers = false` on the second. Trip a probation on the second and run `maintain` on the first. The state must record the rollback.
- **Z4:** hold every hashing permit, then redeem a token `max_redemptions_per_token + 1` times. Release the permits; one more redemption must succeed.
- **Z5:** as a limited `text.administer` actor, (a) reorder `escape_text` before `markdown` and (b) delete and recreate `basic` without `escape_text` through two imports. Both must be refused. After deleting a format, its grants must be gone.
- **Z6:** two applications. Widen a format on A, then on B grant its permission to `anonymous`. It must be refused.
- **Z7:** a load benchmark of anonymous `GET /` with 10 items of 512 KiB basic text, measuring p99 latency of an unrelated route during the flood.
- **Z8:** 100 reset links for throwaway accounts, then one for a target account. Its record must be written individually.
