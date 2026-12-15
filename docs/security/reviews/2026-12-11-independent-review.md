# Independent security review — 2026-12-11

**Scope.** The Corlith repository as of 2026-12-11. In priority order:

1. the plugin sandbox and capability broker (`crates/corlith-plugin` and the kernel's `Host`);
2. the package trust chain and plugin lifecycle;
3. authentication, sessions and authorisation (`corlith-auth`, `corlith-http`, `corlith-kernel`, the `corlith-admin` routes, the CLI);
4. the data layer (`corlith-entity`, `corlith-db`, config import);
5. the AI assistant (`corlith-ai`);
6. the frontend (`frontend/src`);
7. deployment (`Dockerfile`, `compose*.yaml`, settings, `.github/workflows`).

**Nature of the review.** This was a read-only code review: nothing was built, compiled, tested or run, and no containers were started. Every finding comes from reading the source. Comments, documentation and test names in the repository were treated as unverified claims by the authors, not as evidence.

**Method.**
- Read `docs/ARCHITECTURE.md` for the authors' threat model.
- Traced each area's code paths end to end and tried to build concrete attacks: an attacker who is a malicious registry publisher, a capability-less plugin, a low-privilege staff account, or an anonymous visitor.
- Checked whether the existing tests actually exercise the property they claim.
- Rated each finding's confidence:
  - **confirmed**: the full path was read;
  - **likely**: depends on library behaviour not re-verified;
  - **speculative**: plausible, path not fully traced.

---

## Executive summary

The low-level sandbox is well built. The broker gate, SSRF checks (literal hosts, post-resolution checks, DNS pinning, no redirects, no proxy), the archive unpacker, ed25519 `verify_strict` with domain separation, the CAS-guarded plugin state, CSRF, CSP, session handling and the SQL builder all held up when read end to end. The authority model around the sandbox does not hold. Hook subscriptions give a plugin read and write access to all content and to visitor PII without any capability. The consent screen never shows hooks, and filter hooks can grant access that role permissions refused. Separately, any holder of `user.administer` or `role.administer` can make themselves a full administrator. A trusted signing key is not bound to a package id, so one publisher can take over another's installed package and inherit its grants.

## Findings

### Critical

#### C1. Hooks are an ungated capability channel, and the consent UI hides them

- **Where:**
  - `crates/corlith-plugin/src/manifest.rs:359-383`: any hook name is accepted.
  - `manager.rs:914-925`: hooks are registered without any capability check.
  - `crates/corlith-admin/src/plugins.rs:51-111`: `PluginInfo` carries capabilities and routes only, no hooks or permissions.
  - `frontend/src/pages/Admin/Plugins/Index.tsx:98-110,167`: the page says "Each one can only use the capabilities you grant."
  - `crates/corlith-kernel/src/shared.rs:59-63`: `page.props` hands the plugin `auth.user` including the email.
  - Hook table in `crates/corlith-entity/src/hooks.rs:27-40`.
- **Attack:**
  1. A malicious registry package requests only `http:fetch:stats.example.com` (or nothing at all).
  2. It subscribes to `entity.load` at priority 1000, plus `entity.presave` and `page.props`.
  3. The admin sees one capability ("send data to…"), or none, and clicks Enable.
  4. The plugin now receives every loaded entity, including unpublished ones, and every visitor's email and roles on every page view, and sends them out.
  5. With no capabilities at all it can still rewrite any entity on save or load (defacement, link injection).
- **Why checks miss it:** the broker only gates imports. `docs/plugins/authoring.md:200` admits this to plugin authors, but administrators are never told. The pipeline's "capability diff" gate (ARCHITECTURE item 4) also ignores hooks.
- **Confidence:** confirmed.
- **Fix:**
  - Make data-bearing hooks require a capability: `entity.*` needs `entity:read:<type>` (filters need `write`), and `page.props` needs a new `visitor:read`. Enforce this in `start()`/`Manifest::validate`.
  - Show hooks and declared permissions in the consent dialog.
- **Test:** a plugin with no capabilities that subscribes to `entity.load` must fail to enable. The `Admin/Plugins/Index` props must list hooks.

### High

#### H1. Hooks can grant access, contradicting "a hook can never grant what permissions refused"

- **Where:**
  - `crates/corlith-entity/src/service.rs:631-682`: the load filter's `status` and `owner_id` are applied to the entity.
  - `crates/corlith-kernel/src/access.rs:261-272,328-337`: access is decided on that filtered entity.
  - `access.rs:278-297`: `entity.access` is a plain filter chain.
  - `access.rs:478-484`: `..current.data()` writes the filtered `owner_id`/`langcode` back to storage.
- **Attack:**
  - A plugin flips `status:true` on load, so anyone with `content.view_published` can read drafts.
  - It sets `owner_id` to an accomplice on load, so the accomplice's `edit_own`/`delete_own` now apply. The fake owner becomes permanent on the next save.
  - A handler at priority 1000 sets `allowed:true`, undoing any other module's or plugin's deny.
- **Confidence:** confirmed by reading the full path.
- **Fix:**
  - Decide access on the `load_raw` entity.
  - Make `entity.access` a collect hook (deny wins).
  - Build update data from raw storage.
- **Test:** a load hook that sets `status:true` must not make a draft visible to an anonymous visitor holding `view_published`.

#### H2. `user.administer` or `role.administer` is enough to become a full administrator

- **Where:**
  - `crates/corlith-kernel/src/governance.rs:229-236`: `check_assignable` only excludes `anonymous`/`authenticated`.
  - `update_user` (260-307) and `create_user` (239): no check that a non-admin is assigning an `is_admin` role. Lines 300-305 also let them set any user's password and email, including an administrator's.
  - `save_grants` (363+): a `role.administer` holder can grant itself `user.administer`.
- **Why checks miss it:** `ADMIN_FLAG` only guards toggling `is_admin` on a role. `crates/corlith-admin/tests/roles.rs:155-180` tests only that toggle, so the escalation passes CI.
- **Attack:** an editor holding `user.administer` sends `PUT /admin/people/{own id}` with `roles:["administrator"]`.
- **Confidence:** confirmed.
- **Fix:**
  - A non-admin actor may not assign or remove admin roles, or change an admin's password or email.
  - Grants must be a subset of the actor's own permissions, and restricted permissions can only be granted by an admin.
- **Test:** a non-admin `user.administer` holder trying to assign `administrator` must get a 422.

#### H3. A signing key is not bound to a package id, so any trusted publisher can take over another's package

- **Where:** `crates/corlith-plugin/src/manager.rs:313-366`. `install()` never compares the new package's `Verification::Trusted{key}` with `previous.verification`. `package.rs:332-366` only checks "signed by some trusted key".
- **Attack:**
  1. The site trusts publisher A and publisher B (or the shared pipeline key).
  2. B signs `id = A's package`, version+1, with the same capabilities, hooks and routes.
  3. The upgrade keeps `previous.status`, so it is enabled silently. It inherits A's grants (`http:fetch`, `entity:write`), role grants on `plugin.<id>.*` and the kv data.
- **Confidence:** confirmed.
- **Fix:** pin the signer key per id on first install and send a key change to `NeedsReview` (or refuse it).
- **Test:** an upgrade signed by a different trusted key must end in `NeedsReview` with nothing granted.

### Medium

#### M1. A plugin can inject `old`/`errors` shared props to pre-fill admin forms

- **Where:**
  - `crates/corlith-kernel/src/shared.rs:20`: only `site/auth/menu` are protected.
  - `crates/corlith-http/src/inertia/mod.rs:320-334`: plugin `old`/`errors` suppress the real values.
  - `frontend/src/hooks/useAppForm.ts` (`withOld`): `old` is merged into every form.
- **Attack:** a plugin's `page.props` returns `{"old":{"roles":["administrator"]}}`. The People edit form and RoleForm (`is_admin:true`) open pre-filled, and an administrator who clicks Save promotes the user. Injected `errors` can hide real validation failures.
- **Confidence:** confirmed.
- **Fix:** add `old`, `errors` and `flash` to `CORE_KEYS`.
- **Test:** a plugin returning `old` must not appear in the page's props.

#### M2. Consent is not bound to a version (TOCTOU)

- **Where:** `crates/corlith-admin/src/plugins.rs:202-235` and `crates/corlith-plugin/src/manager.rs:431-498`. The enable request carries only the capability list, not the version or manifest digest the admin reviewed. CLI `--grant-all-requested` (`crates/corlith-cli/src/plugin.rs:309-324`) has the same gap.
- **Attack:** a `NeedsReview` upgrade installed by the CLI or the pipeline between dialog open and click gets enabled with its new hooks and routes, as long as its capabilities are unchanged.
- **Confidence:** confirmed.
- **Fix:** submit the reviewed `manifest_sha256` and refuse on mismatch.
- **Test:** install v2 after rendering v1's dialog; the enable must fail.

#### M3. Resource limits leave denial-of-service gaps

- **Where:**
  - `crates/corlith-plugin/src/runtime/mod.rs:554-563` and `limits.rs:15`: `StoreLimits::memory_size` applies per memory (likely), with `max_memories=4`. Real ceiling is about 4×64 MiB plus 32 tables×100k elements, not "across all memories".
  - No semaphore limits concurrent plugin calls.
  - `page.props` runs every hooked plugin, for up to 2 s each, on every request, including anonymous ones.
  - kv has no per-namespace quota (`crates/corlith-entity/src/kv.rs:102-120`): 1,000 × 64 KiB per call means 64 MiB of disk per page view.
  - Plugin log text is written raw, including newlines and ANSI escapes (`crates/corlith-plugin/src/host.rs:62-70`). That allows log forging and about 4 MB per call.
- **Confidence:** confirmed except the per-memory reading (likely).
- **Fix:**
  - A per-plugin concurrency semaphore and a total memory budget.
  - A kv key and byte quota.
  - Escape log messages and rate-limit them.
  - A circuit breaker for plugins that keep timing out.

#### M4. One per-IP login throttle locks everyone out behind a reverse proxy

- **Where:** `crates/corlith-admin/src/auth.rs:63-67` uses only `ConnectInfo`, with no trusted-proxy support. `crates/corlith-auth/src/user.rs:204` sets 50 failures per IP; `throttle.rs:78`.
- **Attack:** an anonymous attacker sends 50 bad logins through the proxy and every user, administrators included, is throttled for the whole window. The same budget also covers config-import step-up. IPv6 clients can rotate addresses inside a /64.
- **Confidence:** confirmed.
- **Fix:** add a trusted-proxy setting, bucket IPv6 by /64, and keep per-IP limits out of known-good flows.

#### M5. A plugin reload drops every plugin hook while recompiling (fail-open)

- **Where:** `crates/corlith-kernel/src/plugins.rs:241-253`. Every provider is removed, then `PluginManager::open` compiles and re-registers plugins one at a time.
- **Effect:** during that time, deny or restrict policies supplied by plugins (`entity.access`, `restrict_query`, `predelete`, `validate`) are absent. Any lifecycle change on another instance triggers this.
- **Confidence:** confirmed by reading.
- **Fix:** build the new registrations first and swap them in atomically.

### Low

- **L1. Plugin UI pages can collect credentials inside the trusted admin layout.** `FIELD_NAME` allows `password` (`frontend/src/components/UiDocumentView.tsx:165`), and the generic route forwards the body to the plugin. Fix: refuse sensitive field names and mark plugin pages as plugin content.
- **L2. AI drafts allow `build.rs` and arbitrary Cargo dependencies** (`crates/corlith-ai/src/draft.rs:13,128-178`). Building a model-produced draft runs native code. This matters once the customise flow feeds untrusted package source to the model. Fix: refuse `build.rs`, proc-macros and git/path dependencies.
- **L3. Cascade delete is a confused deputy (speculative).** A plugin with `entity:write:content` can delete referrers of other entity types through reference `cascade`.
- **L4. The Docker image defaults to `environment=development`.** `Dockerfile` never sets it, so the production guards are off unless the operator opts in.
- **L5. Install race on shared disk.** `write_atomically` (`crates/corlith-plugin/src/manager.rs:1021-1031`) plus the cleanup at `manager.rs:418` mean a stale instance can delete another instance's installed version directory. The digest checks prevent running substituted code, but the result is a denial of service.

### Informational

- **I1.** `app.secret_key` is validated but never used anywhere.
- **I2.** `crates/corlith-http/src/static_assets.rs:30` checks for dot-files on the raw path, so `/build/%2evite/manifest.json` should still be served by `ServeDir`.
- **I3.** CI pins actions by tag, not by SHA.
- **I4.** The broker allows 256-byte kv keys but `KvLimits` allows 255.

## Claims the code does not deliver

- "Everything they can touch is an explicit, admin-granted capability" (ARCHITECTURE) and "can only use the capabilities you grant" (the plugins page): hooks bypass this (C1).
- "A hook can never grant what role permissions refused" (`access.rs`, authoring docs): false through `entity.load` and the `entity.access` chain (H1).
- "Only administrators change whether a role is an administrator role" is true of the flag, but administrator rights can be gained without touching it (H2).
- "Memory ceiling … across all of the component's memories" (`limits.rs:15`): the limit is per memory.
- "Dot-files are not served": not when percent-encoded.
- "Secret used to sign cookies and tokens": the secret is unused.
- `page.props` "handlers may add keys": they can also replace the framework's `old` and `errors`.

## Not covered

- Self-service registration and reset (`account.rs`; not routed).
- SSR response handling in detail.
- The OpenAI and Anthropic streaming and SSE parsers.
- `deps.rs` resolver edge cases.
- The schema DSL identifier quoting (migrations are static).
- `xtask`.
- The fuzz targets.

## Status

Updated from evidence after the integration run of 2026-12-11: a finding is "fixed" only
where the named tests exist and passed in that run (`cargo test --workspace --all-features`,
Vitest, and the Playwright suite against the production-mode Docker stack).

Statuses revised on 2026-12-11 by the second review (`2026-12-11-second-review.md`), on evidence from reading the code.

Statuses below were re-derived on 2026-12-11 (remediation wave 2) from evidence only, using exactly four values: "fix written — exploit test `<name>`, mutation-checked; awaiting independent verification", "fix written — NOT mutation-checked", "open" and "disputed". "Mutation-checked" means the author reverted the guard and saw the named test fail, then restored it; no finding is verified until an independent reviewer confirms it. Earlier status text is condensed in the notes.

| ID | Title | Severity | Status | Notes |
|---|---|---|---|---|
| C1 | Hooks are an ungated capability channel, and the consent UI hides them | Critical | fix written — exploit test `review3::c1_listings_never_reveal_the_visitors_search_terms`, mutation-checked; awaiting independent verification | Data and influence gated by capability; residuals fixed per second review C1 and third review Part 1 (`review2::c1_access_hooks_see_a_minimised_principal`, `c1_page_props_never_carry_the_menu_without_visitor_read`, `review3::c1_the_0_1_adapter_minimises_the_principal_too`). Wave 2: the principal class is admission data, stripped from every delivery without `visitor:read` and pinned in replies (`hook_policy::tests::the_principal_class_is_admission_data_never_delivered_or_changed`, mutation-checked) |
| H1 | Hooks can grant access (load-time status/owner rewrite, `entity.access` deny override) | High | fix written — NOT mutation-checked | The second and third reviews found the fix holding on reading; no mutation check is recorded |
| H2 | `user.administer` / `role.administer` escalate to full administrator | High | fix written — exploit test `authority_gate::t1_a_user_manager_cannot_take_over_a_privileged_account`, mutation-checked; awaiting independent verification | Superseded by second review N3 and third review T1 (single authority gate) |
| H3 | Signing key not bound to package id; any trusted publisher can take over a package | High | fix written — exploit test `review2::n2_a_foreign_publisher_cannot_stop_a_running_plugin`, mutation-checked; awaiting independent verification | See second review N2 and third review N2(b–e); wave 2 moved the kernel's ledger to its own insert-only table (`plugin_ledger::t2_deleting_or_resetting_the_plugin_state_never_resets_a_pin`) |
| M1 | Plugin can inject `old`/`errors` shared props to pre-fill admin forms | Medium | fix written — NOT mutation-checked | The second review found the fix holding on reading; no mutation check is recorded |
| M2 | Consent not bound to the reviewed version (TOCTOU on enable) | Medium | fix written — exploit test `review2::m2_consent_names_the_contents_and_the_signer`, mutation-checked; awaiting independent verification | Consent binds the whole package and signer (`consent_sha256`); manifest-only consent is deprecated (open item) |
| M3 | Resource-limit gaps: memory, concurrency, kv quota, log flooding and forging | Medium | fix written — exploit test `review2::n4_one_plugin_cannot_pin_the_global_slots`, mutation-checked; awaiting independent verification | See second review N4 and third review T4/T5 |
| M4 | Per-IP login throttle becomes a global lockout behind a reverse proxy | Medium | fix written — exploit test `client::tests::m4_a_non_ascii_hop_spoils_only_itself`, mutation-checked; awaiting independent verification | Second-review residual (non-ASCII hop) fixed |
| M5 | Plugin reload drops all plugin hooks while recompiling (fail-open) | Medium | fix written — exploit test `review3::m5_a_version_that_traps_on_every_call_is_never_swapped_in`, mutation-checked; awaiting independent verification | Start-then-swap on every path; held plugins deny (third review T2) |
| L1 | Plugin UI pages can collect credentials in the trusted admin layout | Low | fix written — exploit test `plugins::tests::l1_disguised_secret_labels_are_recognised`, mutation-checked; awaiting independent verification | Plus Vitest `sensitive.test.ts` |
| L2 | AI drafts allow `build.rs` and arbitrary Cargo dependencies | Low | fix written — exploit test `assistant_checks::t3_hostile_drafts_never_reach_the_container`, mutation-checked; awaiting independent verification | See third review T3; builds only in the isolated container. Wave 2: `fork_bombs_and_disk_fills_are_contained` was flaky on every backend run because the probe script itself forked (`sleep`, a counting pipeline) while the bomb held every PID slot: the shell exits with status 2 when it cannot fork. It now waits with shell builtins only and reads the kernel's pids-cgroup accounting (limit in force, tasks within it, forks refused > 0) instead of counting `/proc` entries, which over-counts while the bomb churns (259 against 256 seen once on SQLite); the containment assertion is stricter than before |
| L3 | Cascade delete as a cross-type confused deputy | Low | fix written — exploit test `l3_a_plugin_delete_cascades_only_into_types_it_may_write` (`corlith-kernel/tests/fourth_review.rs`), failed first, mutation-checked; awaiting independent verification | A plugin's delete now carries the plugin's context and every cascaded entity is authorized against its `entity:write:<type>` grant |
| L4 | Docker image defaults to development mode | Low | fix written — NOT mutation-checked | The second review found the fix holding; xtask test `the_image_defaults_to_production_and_development_is_explicit` exists, no mutation check is recorded |
| L5 | Install race on shared disk deletes another instance's version directory | Low | fix written — exploit test `review2::n1_a_failed_install_never_advances_the_stale_cursor`, mutation-checked; awaiting independent verification | See second review N1 |
| I1 | `app.secret_key` is never used | Informational | fix written — NOT mutation-checked | Documented as unused and not a security control (README); no code change to check |
| I2 | Dot-file check bypassable with percent-encoding | Informational | fix written — NOT mutation-checked | The second review found the fix holding; no mutation check is recorded |
| I3 | CI actions pinned by tag, not SHA | Informational | fix written — NOT mutation-checked | Actions pinned by SHA; xtask test `workflow_actions_are_pinned_to_commits` exists, no mutation check is recorded |
| I4 | kv key length limit mismatch (256 vs 255) | Informational | fix written — exploit test `host::tests::i4_plugin_kv_key_limits_match_the_store`, mutation-checked; awaiting independent verification | Both limits are 255; wave 2 added the test tying the broker's limit to the store's |
