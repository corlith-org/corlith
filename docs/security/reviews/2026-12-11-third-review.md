# Third-pass security review — 2026-12-11

**Scope.** Four parts:
- **Part 1:** verification of the second-round fixes: N1, N2, N3, N4, M2, M5, C1 residual, L2, L6, the dependency rule, the governance rework and the closed hook bus.
- **Part 2:** the multi-database kernel (`corlith-db`, per-dialect semantics, SQLite as the default).
- **Part 3:** the unreviewed crates `corlith-media`, `corlith-cache`, `corlith-jobs` and `corlith-mail`.
- **Part 4:** advice to the owner before a public release.

**Nature of the review.** This was a read-only code review. Nothing was built, compiled, tested or run, and no containers were started. Comments, documentation, test names and earlier "fixed" statuses were treated as unverified claims.

**Provenance of findings.**

| Re-traced by the third reviewer | Taken from read-only sub-reviews |
|---|---|
| Every Part 1 verdict on the plugin crate (manager, invoker, guard, hook policy, state, response), the kernel's plugin store and the kernel access path | Media: T6, T10, T13, T14 |
| T1, which re-reads the sub-review finding in `governance.rs:370-559` | Cache, jobs and mail: T7, T8, T9, T12, T18 |
| T2, T4, T5, T17 | DB and multi-DB: T11, T15, T16, T19, and the Scope and Part 2 notes |
| T3, which re-reads the sub-review finding in `draft.rs:258-342` | AI sandbox and governance: the container verdict, and the T1/T3 originals |

Medium and Low findings from the sub-reviews were not all re-traced line by line; their confidence follows the sub-reviews.

---

## Executive summary

**What I did.** I re-traced the plugin crate fixes myself: manager, invoker, guard, hook policy, state, response, the kernel's plugin store and the kernel access path. Four read-only sub-reviews covered media; cache, jobs and mail; the db layer; and the AI sandbox plus governance. I re-read the key lines of their High findings (T1, T3).

**What holds.** The plugin state compare-and-swap (N1), the staging mechanics (N2), start-before-swap (M5), principal minimisation (C1) and the SQL trust boundary hold up well.

**What does not.** Three things stand out:
- **The N3 rule can be bypassed (T1, High).** A non-admin `user.administer` holder can reset the password of any non-admin account, including ones holding restricted powers such as `plugin.administer`. That is full privilege escalation.
- **The dependency-suspension rule is fail-open and crosses publisher scopes (T2, High).** One publisher's routine upgrade silently removes another publisher's access restrictions.
- **The N4 controls do not bound the denial-of-service lever.** Now that failures deny, the lever is larger (T4, T5): anonymous traffic can exhaust a security plugin's time budget, and every access check then denies site-wide.

**New crates.** None of them is ready to wire in as is:
- media: an animated-GIF memory bomb (T6);
- jobs: a unique-key namespace a producer can squat (T7);
- cache: rendered pages can outlive invalidation (T8).

## Part 1: second-round fixes

| Finding | Verdict | Evidence | What remains exploitable |
|---|---|---|---|
| N1 CAS + `peek` | Holds | `kernel/plugins.rs:112-125` (`peek` never moves `seen`); `manager.rs:1839-1853` decision reads use peek; `swap` CAS `:156-201`; `open` is the only adopting `load` (`manager.rs:360`) | Nothing found on any backend: the CAS is a portable `UPDATE … WHERE revision=`. Side issue: every refresh builds new gates, budgets and breakers (`manager.rs:370-375`, `guard()`), so any state change resets a misbehaving plugin's breaker. |
| N2 ledger + staging | Holds mechanically; incomplete as an invariant | Staging `manager.rs:627-641`, `701-752`; foreign candidates cannot displace own `:709-718`; version check ignores staged `:485-493`; approve binds consent `:781-799` | (a) Staged code is compiled (`compile_cached`, `:473`) but not instantiated or hooked. (b) Approve does not re-check that the signer is still trusted (`:761-842`). The same holds for `enable` and boot, so removing a compromised key from `trusted_keys` does not stop installed or staged packages. (c) `keys_for` (`:110-114`): `<hex>@` with an empty prefix trusts every id, and `@acme` matches `acmecorp_*`. (d) The ledger lives in the same JSON row as the records (`state.rs:355-361`), so it is append-only only by convention; deleting the `plugin_state` row resets every pin. (e) Each foreign staging appends a manifest binding (`:727-731`). 256 of them evict the `ambiguous` mark (`state.rs:244-245`), and manifest-only consent is accepted again (see M2). |
| M5 start-before-swap | Holds for install, approve, enable, activate and reload | `prepare` then `commit` (`manager.rs:617-625`, `842-857`, `1277-1283`) | `prepare` only compiles and checks; the plugin runs no start code. A version that traps on every call still swaps in (then the failure table applies). Boot (`:388-416`) and unmet dependencies leave a plugin **inactive with its restrictions absent**. |
| N4 gates / budget / background | Incomplete | `guard.rs:56-73`, `102-120`; `invoker.rs:206-245` | See T4 and T5. The budget is checked before queueing and charged after, so 32 queued calls bypass it. The 32-slot background lane is shared, and one plugin can fill it, because the permit is taken before the plugin's own gate. |
| N4 failure table | Applied as described | `hook_policy.rs:232-255`; `invoker.rs:149-164`; kernel `access.rs:559-566` | Quantified in T4. The breaker does not bound it: `busy` is not a fault (`guard.rs:205-215`), and an open breaker itself denies. |
| M2 consent digest | Holds for the new path; legacy path weak | `state.rs:119-136`; `manager.rs:949-966` | Manifest-only consent comes back after ledger eviction, N2(e). Low, because it needs a trusted foreign key plus a stale admin tab. |
| L6 response headers | Incomplete | `response.rs:130-140` takes the essence with `split(';').next()`; headers are inserted verbatim at `admin/plugins.rs:873-875` | `content-type: text/plain;,text/javascript` passes the check, and browsers extract the *last* MIME type in a comma list (Fetch "extract a MIME type"). The same-origin script gadget is back. Likely. Fix: reject `,` and anything after parameters; re-serialise the type from the parsed essence. |
| Dependency rule | Wrong (fail-open) | `manager.rs:1535-1599`, `2219-2228`, `stop` `:1818-1834` | T2. |
| C1 minimised principal | Holds on bus delivery for both access payload shapes | `hook_policy.rs:466-498` (the `account` key is always present, `access.rs:549-556`; context `kind:"principal"`, `access.rs:191-197`). `prepare_for` runs on Observe and Full (`invoker.rs:135`, `146`, `150`) | Residual: `restrict_query` receives `query.describe()`, which includes `owner` and `title_contains` (`entity/query.rs:428-436`). Plugins therefore see editors' search terms (`admin/content.rs:106`). Direct `call_hook` (`manager.rs:1306-1314`) also goes through `hook()`, so it is minimised. I did not verify the 0.1 adapter. |
| N3 role assignment | Incomplete | `governance.rs:380-393`, `417-441`, `537-556` | T1. Also, a limited `role.administer` holder can delete a role or revoke restricted grants it cannot assign (`:652-679`, `802-837`). |
| Governance lock / Scope | Holds today | Sub-review: lock-row `UPDATE` first, `BEGIN IMMEDIATE`, MySQL forced to READ COMMITTED (`db.rs:101`) | Latent: `Scope` has no poisoned state. A failed `RELEASE`, or a backend that rolls back the whole transaction (MySQL 1213, SQLite FULL/IOERR), lets later statements autocommit, and `commit()` reports Ok (`scope.rs:87-92`, `229-237`). No caller swallows such errors today. Three writers run outside the lock: CLI `role.rs:64`, `access.rs:507-520` (bundle revokes, not atomic) and `system.rs:156`. |
| L2 container | Container holds; the pre-compile checks do not | `assistant.rs:307-377` (`--network none`, `--read-only`, uid 10001, cap-drop, limits; the draft's own manifest is never sent) | T3: the `ai draft` CLI path writes the draft's own `Cargo.toml` for the operator to build. The sandbox has no lockfile (`assistant.rs:499-505`), so it resolves the newest serde_derive and wit-bindgen proc-macros on every fetch. The target cache grows without bound. |
| Closed bus vetoes | Incomplete | `core/hooks.rs:229-237` (only `try_filter`); entity `collect` checks `is_closed` | Kernel `hooks_allow` (`access.rs:543-548`) treats "no providers" as allow, and a closed bus has no providers, so on a closed bus access hooks *allow*. Low: this needs work running after the owner is dropped. |

## New findings

### High

**T1. A user manager takes over privileged non-admin accounts.**
- **Where:** `kernel/governance.rs:503-511`, `537-556`; the guard is only `account_is_admin` (`:380-393`).
- **Attack:** A holds `user.administer`. B holds a non-admin role carrying restricted `plugin.administer` or `role.administer`. A submits B's update with B's roles unchanged and a new password.
  - `changed` is empty, so `check_role_changes` refuses nothing.
  - B is not an admin, so the guard passes.
  - A logs in as B. Changing B's email and then using the reset flow works the same way.
- **Gain:** every restricted power short of administrator, including plugin install, which leads on to code and capabilities.
- **Confidence:** confirmed by reading the full path.
- **Fix:** for a limited actor, `update_user`, `set_user_status` and `delete_user` must require that every role of the target passes `check_role_changes`, evaluated inside the lock.
- **Test:** role `ops` with `plugin.administer` is assigned to B; A has only `user.administer`; A sets B's password and gets 403, and B's hash is unchanged.

**T2. A dependency upgrade turns off another publisher's restrictions.**
- **Where:** `manager.rs:606-616` (an auto-activated upgrade with no review reasons), `1546-1598`, `suspend` `:2219`, `stop` `:1818-1834`.
- **Attack:** publisher P owns `p_lib`; its key may be scoped to `p_`. Tenancy plugin T (another publisher) depends on `p_lib ^1` and supplies `restrict_query` and `access` hooks.
  - P publishes `p_lib 2.0.0`, which needs no new capabilities, so it auto-activates.
  - T is set to NeedsReview and `stop`ped: its hooks are removed, and missing hooks mean no restriction.
- **Gain:** cross-tenant reads site-wide, without any admin action. This crosses key scoping.
- **Confidence:** confirmed by reading.
- **Fix:**
  - Stage the upgrade for review when it would suspend an enabled dependent of another publisher.
  - Or keep the dependent running against the old dependency, or fail its classes closed while it is suspended.
  - Let plugins declare `fail_closed_when_absent` on collect hooks, which leaves a denying stub registered.
- **Test:** T restricts listings and depends on `p_lib ^1`. Installing `p_lib 2.0.0` must either stage, or leave the listing still restricted.

**T3. `ai draft` output runs arbitrary code on the operator's machine.**
- **Where:** `ai/draft.rs:313-317` lets any crates.io dependency through (`continue`). `[workspace.dependencies]` with `x={workspace=true}` reaches git and path dependencies. The `build.rs` check (`:350`) is case-sensitive. The SDK path test (`:326-331`) only checks the final path component. `cli/ai.rs:163-185` writes the draft as is.
- **Attack:** untrusted package source fed into the customise flow prompt-injects the model. Its draft adds `serde = {version="1", features=["derive"]}` or a typosquat crate with a `build.rs`. The operator runs `cargo build`, and code runs on the operator's machine.
- **Confidence:** confirmed by the sub-review; I re-read `:258-342`.
- **Fix:** an allow-list. Discard the draft's `Cargo.toml`, write `CompileCheck::manifest` (SDK only, `build=false`), and run `forbidden_constructs` in `BuildCheck`.
- **Test:** each of those manifests and a file named `Build.rs` must produce a `BuildCheck` error.

**T4. Fail-closed hooks give anonymous visitors a site-wide denial.**
- **Where:** `guard.rs:102-120`; `invoker.rs:225-245`; `access.rs:565`; `entity/service.rs:647-650`.
- **Mechanism:** each security plugin has one budget of 20 s of call time per 10 s (`limits.rs:108-109`). Every anonymous page view or listing charges it.
  - A plugin whose `access` or `restrict_query` hook takes 10 ms exhausts the budget at about 200 req/s (2,000 calls per 10 s).
  - For the rest of each interval every check returns `budget`, which denies: content returns 404 and listings fail for *all* users, admins included.
  - Five deadline timeouts in a row (a slow `http:fetch` upstream) open the breaker, which denies everything for 30 s and can be re-armed.
- **What zero-capability plugins can do:** they cannot deny directly. Each holds 8 of the 64 shared running slots through `page.props` (awaited inline, `shared.rs:64-68`). **Eight such plugins (one publisher, eight ids)** saturate the shared gate, and every collect hook then gets `busy`, which also denies.
- **Confidence:** confirmed by reading; the thresholds come from the defaults.
- **Fix:**
  - Budget per principal or per IP class as well as per plugin.
  - Reserve shared slots for collect, veto and alter classes.
  - On budget exhaustion, cache the last decision per (plugin, entity), or degrade to permission-only *deny-for-anonymous, allow-for-admin*.
  - Make `busy` from the shared gate never count against a non-offending plugin.
- **Test:** an `access` plugin that takes 10 ms; 300 anonymous req/s for 10 s; an admin's view of a published node must still succeed.

**T6. Animated GIF memory and CPU bomb (media).**
- **Where:** `media/image.rs:243-279`.
- **Attack:** any user uploads a ~10 KB GIF with an 816×816 canvas and 300 frames. Every frame is decoded into a full-canvas buffer, so 200M pixels, about 800 MB, are held per upload. The GIF encoder runs at speed 1 (the slowest). Two concurrent uploads take about 1.6 GB and both image permits.
- **Confidence:** confirmed by the sub-review against the `image` 0.25 sources.
- **Fix:** stream frames, count the canvas against `max_alloc_bytes`, `new_with_speed(…,10)`, lower `max_total_pixels`, add a wall-clock budget.
- **Test:** that GIF with `max_alloc_bytes=64MiB` must be refused.

### Medium

**T5. The budget is bypassed through the queue, and the background lane can be monopolised.**
- **Where:** `invoker.rs:231-234` checks the budget *before* waiting in the plugin's own queue (32 deep), and charges only on completion. `invoker.rs:208` takes the shared background permit before the plugin's own gate.
- **Effect:**
  - A plugin effectively keeps all 8 running slots busy for the whole interval.
  - One plugin's notify subscriptions sleeping just under 1 s hold all 32 background permits, so every other plugin's notifications (audit, cache invalidation) are silently dropped (`:209`).
- **Confidence:** confirmed by reading.
- **Fix:** check the budget after entering the plugin's own gate; give each plugin its own background permits (≤ 4) and count drops per plugin.
- **Test:** plugin A sleeps on `entity.saved`; plugin B's audit handler must receive 100% of 100 saves.

**T7. Global unique-key namespace in jobs (Medium-High, latent).**
- **Where:** `jobs/queue.rs:465-486`; schedule keys `schedule:<name>:<tick>` (`schedule.rs:389-393`).
- **Attack:** a future sandboxed producer enqueues the predictable keys of the next ticks with `run_at` 10 years out. Core scheduled jobs then deduplicate to the squatter and never run: the default quota of 1,000 covers about 41 days of an hourly job.
- **Related:** producers may also pick any queue and `priority(i32::MAX)` (`job.rs:292-334`), which starves reset mail.
- **Fix:** namespace keys by producer and type; reserve `schedule:`; for package producers force the queue, clamp priority and bound `run_at`.
- **Test:** squat the next tick, run the scheduler, and a core job must exist.

**T8. Rendered pages ignore the invalidation stamp (cache).**
- **Where:** `cache/cache.rs:403-419`; `from_metadata` sets `stamp: None` (`:73`).
- **Effect:** a render that read data before an unpublish or access revoke stores the stale page after the invalidation, kept as `Permanent`.
- **Fix:** take the stamp on miss and thread it into `set_rendered`.
- **Test:** snapshot, then `invalidate_tags`, then `set_rendered`, then `get_rendered` must return `None`.

**T9.** A heartbeat error does not abort the job handler (`jobs/queue.rs:782-784`). Together with wall-clock lease checks, the same job runs twice, so mail containing tokens is sent twice.

**T10.** Media dedup ignores visibility and anonymous ownership (`upload.rs:358-368`, `files.rs:284-304`). Re-uploading as private returns the existing public record, and anonymous uploaders can probe each other's files.

**T11.** The SQLite database, WAL and SHM files are created with umask permissions (`db.rs:422-428`, `Dockerfile:83`). Session ids are stored in plaintext, so any local reader can hijack sessions.

**T12.** Account enumeration by timing (`mail/notifier.rs:130`): for existing accounts the reset path enqueues inside the request.

### Low

- **T13.** A later scan-hook handler can rewrite `infected` to `clean` (`media/scan.rs:87-103`).
- **T14.** The SVG filter misses namespace-prefixed `<h:script>` (`svg.rs:29-45`). This is harmful only where storage is served directly.
- **T15.** The production in-memory SQLite check misses `sqlite:` and `?vfs=memdb` (`settings.rs:138-141`).
- **T16.** Step-up failure counting is a lost-update read-modify-write across instances (`step_up.rs:55-75`).
- **T17.** Every plugin route and asset request takes the process-wide lifecycle mutex plus a DB read (`kernel/plugins.rs:653`, `478`). An install that compiles stalls all plugin routes.
- **T18.** `header:authorization` cache contexts yield `Cache-Control: public` (`cache/metadata.rs:143-148`).
- **T19.** Pending sign-ups can be renamed and their links voided with a case or Kelvin-sign variant of the email (`auth/account.rs:142-168`).

## Part 4: what to tell the owner before a public release

1. **Automatic upgrades are the trust model, and nothing reviews code.** An upgrade from the pinned key that requests no new capability auto-activates (`manager.rs:606-694`). So whoever controls a publisher key, or the AI agent holding it, ships arbitrary new behaviour, including a `restrict_query` that returns nothing, to every site immediately. Key revocation is not enforced on installed code (N2 b).
   - Needs a human design: transparency-log or registry-side review, staged rollouts, per-site update approval for plugins with collect or alter hooks, and enforced revocation.
2. **"Plugin absent" means fail-open; "plugin failing" means fail-closed.** Both are levers:
   - Absence through dependency suspension (T2), boot failure, uninstall or a closed bus removes restrictions.
   - Failure through budget, busy or breaker (T4) denies the whole site.

   Restriction-supplying plugins need a declared "security-critical" status that keeps a denying stub when absent, and resource controls that cannot be driven by anonymous traffic. More patching of individual paths will not fix this.
3. **The authority model has no single gate.** T1 shows the N3 fix again covered the reported delta (role changes) and not the invariant ("never act beyond what you hold", which includes credentials of more-privileged accounts). The second review's "one authority-change gate" with an enumerated writer registry is still not built: CLI `role.rs:64`, `access.rs:507-520` and `system.rs:156` write outside it, and N5 (config import) is still open.
4. **Media must not ship before T6, T10 and T13 are fixed** and the image pipeline is fuzzed under a memory cgroup. Jobs needs producer namespacing (T7) before any sandboxed producer exists.
5. **A human should audit the plugin admission code and the AI build path:** `guard.rs`, `invoker.rs`, `draft.rs` and `assistant.rs`. These are the places where denylists and "fixed" claims kept being wrong.

## Design decisions for the project owner

1. **How plugin code updates are trusted.** Should an upgrade from the pinned publisher that requests nothing new keep activating automatically on every site? The alternatives are:
   - registry-side review or a transparency log;
   - staged rollouts;
   - per-site approval for plugins holding `collect`/`alter` hooks.

   Separately, should removing a key from `trusted_keys` stop already-installed and staged packages signed by it?

   *Owner decision (2026-12-11):* upgrades stay automatic, except that by default
   (`plugins.install_gate = "stage_security_critical"`) an upgrade of a security-critical
   plugin is staged and waits for an administrator's approval while the running version keeps
   running; `auto` and `stage_all` remain available. Tested end to end for all three modes
   (`install_gate::*` in `corlith-admin`).
2. **What happens when a security-relevant plugin is absent, and what when it is overloaded.** Today absence (dependency suspension, boot failure, uninstall) fails open, while failure (budget, busy, breaker) fails closed site-wide. Decide:
   - whether restriction-supplying plugins can declare themselves security-critical, so that their absence denies;
   - how per-plugin resource limits are kept from being driven by anonymous traffic.
3. **One authority-change gate.** Decide whether to build the single policy function that every role, grant, assignment, account-credential, config-namespace and plugin-state writer must pass (admin, CLI, import, plugin host), with the rule "an actor confers or touches only what it holds", and a registry test that fails when a writer bypasses it.

## Not covered

- The 0.1 interface adapter's principal filtering.
- Wasmtime memory and table accounting.
- The mail TLS code beyond the sub-review's summary.
- Cache deserialisation details.
- Frontend props.
- Re-running any test or mutation check (not permitted during this review).

## Status

Statuses below were re-derived on 2026-12-11 (remediation wave 2) from evidence only, using exactly four values: "fix written — exploit test `<name>`, mutation-checked; awaiting independent verification", "fix written — NOT mutation-checked", "open" and "disputed". "Mutation-checked" means the author reverted the guard and saw the named test fail, then restored it; no finding is verified until an independent reviewer confirms it. Earlier status text is condensed in the notes.

Fourth review (2026-12-11, `2026-12-11-fourth-review.md`): the statuses of the findings it judged are replaced by its verdict; the other rows are unchanged.

| ID | Title | Severity | Status | Notes |
|---|---|---|---|---|
| T1 | A user manager takes over privileged non-admin accounts | High | verified closed by fourth review (exploit test `authority_gate::t1_a_user_manager_cannot_take_over_a_privileged_account`) | Admin HTTP: `governance::t1_user_managers_cannot_take_over_privileged_accounts`. Wave 2: raw mutators require the gate's witness (`authority_writers::raw_mutators_need_the_gates_witness`) |
| T2 | A dependency upgrade suspends another publisher's restriction plugin | High | reopened — see fourth review F1 (exploit test `review3::t2_a_dependency_upgrade_never_lifts_another_publishers_restrictions`) | Also `t2_a_held_dependent_keeps_denying_until_an_administrator_decides`, `t2_a_plugin_that_cannot_start_at_boot_keeps_denying`, `t2_a_state_reload_never_lifts_restrictions`. Wave 2: held state, itemised removal confirmation (server-enforced) and key revocation in admin and CLI (`security_critical::*`, `cli::security_critical_plugins_and_key_revocation`; the confirmation and admin-only revocation mutation-checked) |
| T3 | `ai draft` output runs arbitrary code when the operator builds it | High | reopened — see fourth review F3 (exploit test `assistant_checks::t3_hostile_drafts_never_reach_the_container`) |  |
| T4 | Fail-closed hooks plus a per-plugin budget let anonymous traffic deny the whole site | High | not verified by fourth review (exploit test `principal_classes::t4_anonymous_load_never_denies_administrators_or_editors_through_http`) | Plugin crate: `review3::t4_anonymous_load_never_denies_an_administrator`. Wave 2: every hook payload a plugin gets during a request carries the request's principal class; end to end through HTTP with injected time (a slow `load`/`presave` restriction plugin, 40 anonymous views a second for 10 s; administrator and editor requests all succeed). Before: "second 0: an administrator was refused under anonymous load … left: 500". Mutation: removing `set_acting_class` makes it fail again |
| T5 | Budget checked before queueing; one plugin monopolises the shared background lane | Medium | not verified by fourth review (exploit test `review3::t5_queued_calls_cannot_overshoot_the_budget`) |  |
| T6 | Animated GIF memory and CPU bomb in media normalisation | High | verified closed by fourth review (exploit test `review3::t6_animated_gif_frame_bomb_is_bounded_in_memory_and_time`) |  |
| T7 | Global unique-key namespace and unrestricted queue/priority in jobs (latent) | Medium | verified closed by fourth review (exploit test `review3::t7_unique_keys_are_namespaced_by_producer`) |  |
| T8 | Rendered pages ignore the invalidation stamp | Medium | verified closed by fourth review (exploit test `review3::t8_rendered_output_computed_before_an_invalidation_is_never_valid`) |  |
| T9 | Heartbeat failure does not abort the handler; double execution | Medium | not verified by fourth review (exploit test `review3::t9_a_failed_renewal_cancels_the_handler`) |  |
| T10 | Media dedup ignores visibility and anonymous ownership | Medium | verified closed by fourth review (exploit test `review3::t10_reupload_as_private_never_returns_the_public_record`) |  |
| T11 | SQLite database, WAL and SHM files created with umask permissions | Medium | not verified by fourth review (exploit test `connection::t11_sqlite_files_are_owner_only`) | Wave 2: run on Linux in the developer-workspace container (umask 022), strengthened so it cannot pass with no file checked; disabling `owner_only` makes it fail there. Session ids: `sessions::session_ids_are_not_stored_in_plain_text`. Production-image file modes: see the wave-2 report |
| T12 | Password-reset timing enumeration through the notifier | Medium | reopened — see fourth review F4 (exploit test `review3::t12_reset_requests_write_the_same_for_known_and_unknown_addresses`) |  |
| T13 | Scan-hook verdict can be overridden by a later handler | Low | verified closed by fourth review (exploit test `review3::t13_a_later_scan_handler_cannot_clear_an_infected_verdict`) |  |
| T14 | SVG filter bypassed with namespace prefixes | Low | verified closed by fourth review (exploit test `review3::t14_namespace_prefixed_and_escaped_svg_content_is_refused`) |  |
| T15 | In-memory SQLite production check bypassable | Low | not verified by fourth review (exploit test `settings::tests::production_enforces_safety`) |  |
| T16 | Step-up failure counting loses updates across instances | Low | not verified by fourth review (exploit test `step_up::t16_concurrent_step_ups_never_exceed_the_budget`) | Wave 2: two `App` instances on one database; against a read-modify-write `throttle::admit` (count, then record) the test fails on all four backends (16, 16, 16 and 13 guesses checked, budget 5), and passes with the fix on all four |
| T17 | Plugin routes and assets serialise on the lifecycle mutex | Low | not verified by fourth review (exploit test `multi_instance::t17_requests_never_wait_for_a_lifecycle_operation`) |  |
| T18 | `header:authorization` cache contexts yield `Cache-Control: public` | Low | verified closed by fourth review (exploit test `review3::t18_credential_varying_output_is_never_public`) |  |
| T19 | Pending sign-ups can be renamed/voided with folded email variants | Low | not verified by fourth review (exploit test `self_service::t19_a_variant_address_cannot_rename_or_void_a_pending_sign_up`) |  |

Part 1 items (and wave-2 additions):

| Item | Status | Notes |
|---|---|---|
| N3 residual: a limited `role.administer` holder deletes a role or revokes restricted grants it could not assign | verified closed by fourth review (exploit test `authority_gate::a_limited_role_administrator_retires_only_what_it_could_assign`) |  |
| Governance: three writers outside the lock | verified closed by fourth review (exploit test `authority_writers::only_the_gate_writes_authority`) | Also `authority_gate::changes_are_audited_atomically` |
| `Scope` has no poisoned state | fix written — exploit test `scope::a_backend_rollback_poisons_the_scope_on_sqlite`, mutation-checked; awaiting independent verification | Also `scope::a_deadlock_victim_never_commits_half` |
| Closed bus: access hooks allow | verified closed by fourth review (exploit test `plugin_security::a_closed_bus_denies_access_decisions`) |  |
| Decision caches outlive revocations (wave 2; follow-up of T4) | reopened — see fourth review F5 (exploit test `decision_cache::a_cached_allow_never_outlives_a_change_on_another_instance`) | Before: "another instance's settings change: the cached allow was used … left: 200, right: 404". Fix: a shared decision epoch moved inside the change's transaction and checked once per request, every entity save clears all decisions; also `a_cached_allow_never_outlives_a_revocation` (in-process paths, which already passed before the change) and the tripwire `every_configuration_writer_moves_the_decision_epoch`. Residuals in the open items |
