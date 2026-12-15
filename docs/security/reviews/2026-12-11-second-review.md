# Second-pass security review — 2026-12-11

**Scope.** Two parts:
- Verification of the 18 findings of `2026-12-11-independent-review.md` (C1, H1–H3, M1–M5, L1–L5, I1–I4).
- Areas the first review did not cover:
  - self-service accounts and sessions (`corlith-auth`);
  - SSR (`corlith-http`, `frontend/src/ssr.tsx`);
  - the AI provider stream parsers and the draft compile path (`corlith-ai`);
  - the plugin dependency resolver;
  - the query builder and JSON layer (`corlith-db`);
  - config export and import;
  - `xtask` and `.github/workflows`;
  - the admin frontend additions.

Out of scope: `corlith-jobs`, `corlith-mail`, `corlith-cache` and `corlith-media`.

**Nature of the review.** This was a read-only code review: nothing was built, compiled, tested or run, and no containers were started. Comments, documentation, test names and the first review's "fixed" statuses were treated as unverified claims.

**Provenance of findings.**

| Re-traced by the second reviewer | Taken from read-only sub-reviews |
|---|---|
| Every Part 1 verdict except L2 and I3, and I4, which was not re-verified | L2 (compile path) and I3 (workflows) |
| N1, N2, N3, N4 and L6 | N7 and L7, from the config sub-review |
| N5: the sub-review traced it; the permission checks and the import path were re-read | N8 and L8, from the SSR/AI sub-review |
| N6: the sub-review traced it; `UserService::update` was re-read | L9 and L10, from the CI/resolver/frontend sub-review |
| | L11 and L12, from the auth sub-review |

Where a sub-review finding was not fully re-traced, its confidence says so.

---

## Executive summary

**What I did.** I traced each of the 18 claimed fixes end to end. Parts of Part 2 went to four read-only sub-reviews; I re-read the key paths of their main findings myself, and the confidence notes below say which ones.

**What holds.** The data and influence side of the hook policy holds: typed scopes, Observe versus Full delivery, frozen identity keys. So do access decisions on stored entities, deny-wins access hooks, the trusted-proxy parser, plugin asset serving and the Docker default.

**What does not.** Several fixes closed the reported instance but not the invariant behind it, and one fix introduced a regression:
- **H2:** escalation is still open through role assignment.
- **H3:** pinning turned "takeover" into "kill switch plus version squat".
- **L3:** the "by design" exemption is exactly the reported attack.
- **L5:** the shared-state re-read defeats the plugin-state compare-and-swap (CAS).
- **M3:** one plugin can starve every other plugin's calls, and their deny hooks then deny.

**New areas.** The most serious are:
- `config.administer` can rewrite bundle structure and plugin settings, and export plugin secrets.
- Email and status changes neither end sessions nor invalidate reset tokens.
- CLI config import can silently re-grant anonymous viewing.

**Caveat.** `governance.rs:103-131` and `step_up.rs:69` are still hard-wired to Postgres (`Transaction<Postgres>`, `pg_advisory_xact_lock`, `$1`). That looks mid-refactor; I reviewed the logic only.

## Part 1: claimed fixes

| ID | Verdict | Evidence | Still exploitable |
|---|---|---|---|
| C1 | Fix holds for data and influence; incomplete for privacy and availability | `hook_policy.rs:614-646`, `manager.rs:243-270` | Holders of `entity:read:T` subscribed to `entity.T.access` or `restrict_query` get every visitor's account UUID, roles and permissions on every view or list (`access.rs:184-198`, `566-574`); the consent text (`hook_policy.rs:143`) never mentions this. `page.props` still carries the per-visitor `menu` (`shared.rs:62`), which shows the visitor's privilege level to a plugin with no capabilities. Read-only (Observe) delivery is awaited on the request path, up to 2 s and 500M fuel per call; see N4. |
| H1 | Holds | `access.rs:601-665` (`get_raw`, deny-wins at `575-583`); `FROZEN_ENTITY_KEYS` at `hook_policy.rs:109-116`; updates built from storage at `access.rs:728-750` | Nothing found. |
| H2 | Fix incomplete | `governance.rs:421-430` blocks only *administrator* roles; "only what you hold" exists only in `save_grants` (`552-588`) | A non-admin `user.administer` holder can give **themselves** any non-admin role, for example one holding `plugin.administer`, `config.administer` or `role.administer` (all restricted). `governance::user_managers_cannot_escalate` tests only the administrator role. See N3. |
| H3 | Fix incomplete (new abuse) | `manager.rs:493-511`, `548-561`, `568`; the pin is just `record.verification` | See N2: any trusted key can stop any plugin and take over its pin. The pin is also lost on uninstall (`manager.rs:738`), so after uninstall any trusted key can claim the id. |
| M1 | Holds | `shared.rs:76-88` | Residual (defence in depth): `merge_shared` (`props.rs:295-309`) lets `page.props` fill **any** key a page omits. Today's forms send `null` (`people.rs:119`, `roles.rs:87`), so this is not exploitable. |
| M2 | Fix incomplete (low) | `manager.rs:636-645` binds `manifest_sha256` only | After uninstalling, reinstalling the *same version* with different wasm, assets or signer keeps the manifest digest, so stale consent still enables it. Bind `contents_sha256` plus the signer key. |
| M3 | Fix incomplete | `manager.rs:274-276`: global gate entered before the plugin's own gate | See N4. |
| M4 | Holds, with one likely bypass | `client.rs:24-49` | `value.to_str().unwrap_or("")` (`client.rs:34`): a header line with obs-text bytes becomes empty and stops the walk at the proxy. nginx's `$proxy_add_x_forwarded_for` *concatenates* the client's value with the real address into one line. A client sending `X-Forwarded-For: \xff` therefore charges its failures to the proxy's bucket, and 50 failures bring back the global lockout. Fix: on a non-ASCII line, use the trusted proxy's last appended hop or reject the request. Test: `["\xff, 198.51.100.7"]` from a trusted peer must yield 198.51.100.7. Likely. |
| M5 | Fix incomplete | Reload path fixed (`kernel/plugins.rs:273-330`). Local `install`, `enable` and `activate` still do `stop` then `start` (`manager.rs:568`, `691`, `961`) | An upgrade whose `start` fails is silently set to `Disabled` (`manager.rs:570-575`). A broken auto-published version of a deny or tenancy plugin removes its restrictions site-wide (fail-open). |
| L1 | Fix incomplete (low) | Denylist at `admin/plugins.rs:715-764` | Labels such as "Passwort" or "Kennwort", or a zero-width space inside "pa​ssword" (split by `!is_alphanumeric`), pass. So does instruction text outside the field label. |
| L2 | Partly (as the authors say), plus a new issue | sub-review | The compile check runs cargo under the shared `temp_dir()/corlith-qualify` (`cli/ai.rs:39`, `kernel/assistant.rs:310-328`). Cargo config discovery from `/tmp/.cargo` and a world-writable target directory let another local user run code as the operator. `#![debugger_visualizer]` is not refused. Likely. |
| L3 | Fix wrong | `access.rs:442-445`: a null context skips cascade authorization | A plugin delete (`host.rs:386`, no context) cascades into entity types the plugin holds no `entity:write` for. That is the originally reported scenario; the status entry calls it "by design". |
| L4 | Holds | `Dockerfile:90`; `settings.rs:475-500` | None. |
| L5 | Fix wrong (regression) | `manager.rs:1345-1370` re-reads through `services.state.load()`, and `PluginStateTable::load` sets `seen` (`kernel/plugins.rs:103-117`) | See N1. |
| I1 | Holds | `settings.rs:430-436` | None. |
| I2 | Holds | `static_assets.rs:56-70` | None. |
| I3 | Holds (sub-review) | Actions pinned by SHA | Nit: `actions/checkout` lacks `persist-credentials: false` (`ci.yml:20,55,68`). |
| I4 | Not re-verified | — | — |

## New findings

### High

**N1. Plugin-state CAS defeated by the L5 "re-read".**
- **Where:** `crates/corlith-plugin/src/manager.rs:1345-1370` and `1383`, called from `594` (`discard`, which runs on every install that prunes a version), `588` and `747`; `crates/corlith-kernel/src/plugins.rs:103-117`, `268-272`.
- **Attack:** instance B disables a malicious plugin, or an upgrade sets it to NeedsReview.
  1. Instance A, holding an older snapshot, runs an install that prunes a version. `discard` calls `referenced()`, which calls `load()`, which moves `seen` to B's revision.
  2. `refresh_locked` now finds `stored == seen` and never rebuilds.
  3. A's next lifecycle save writes its stale snapshot, passes the CAS, and re-enables the plugin with its old grants on every instance.

  The gain is undoing incident response; an automated install pipeline triggers it routinely.
- **Why missed:** the CAS test never calls `load()` between saves. `plugins.rs:463` already says a separate store is needed, but the manager's own re-reads don't use one.
- **Confidence:** confirmed by reading.
- **Fix:** add a non-mutating `PluginStateStore::peek()` and use it in `referenced` and `installed_in_shared_state`.
- **Test:** store A loads rev 1; B saves rev 2; A runs `referenced()`; then `A.save(stale)` must fail with `STALE_STATE`.

**N2. Any trusted publisher can stop, re-pin and version-squat another publisher's plugin.**
- **Where:** `manager.rs:482-511`, `548-561`, `568-569`.
- **Attack:** publisher B, trusted for any id, publishes `id = A's plugin`, version `999.0.0`.
  1. `install` stores it as `NeedsReview` with B's `verification` and stops A's running version. A's access, restrict and validate hooks vanish (fail-open).
  2. The pin is now B. A's real fix, signed by A, is a "publisher change" and has to be higher than 999.0.0.
  3. If an admin clicks through review, B inherits A's `plugin.<id>.*` role grants and its config.
- **Why missed:** the trust test checks only that B "inherits nothing".
- **Confidence:** confirmed by reading.
- **Fix:**
  - Keep pins in a separate append-only ledger, not on the active record.
  - Stage a different-key upgrade beside the running version without stopping it or touching `installed_versions`.
  - Optionally scope trusted keys to id prefixes.
- **Test:** with A v1 enabled, install B-signed v999. v1 must keep serving hooks, and A-signed v2 must then install as a normal upgrade.

**N3. Escalation through role assignment** (H2 residual).
- **Where:** `governance.rs:373-387`, `421-430`.
- **Attack:** an editor with `user.administer` sends `PUT /admin/people/{self}` with `roles:["site_manager"]` (a role holding `plugin.administer`). They can then install plugins and grant them capabilities such as `entity:write` and `http:fetch`.
- **Confidence:** confirmed.
- **Fix:** a non-admin actor may add or remove a role only if every permission of that role is held by the actor and is not restricted. Apply the same rule in `create_user`.
- **Test:** a `user.administer`-only actor assigning a role that grants `plugin.administer` gets 422.

### Medium

**N4. Concurrency gates let one plugin starve all others, and deny-wins turns that into a DoS** (M3 residual).
- **Where:** `manager.rs:274-276`; Observe awaited inline at `259-264`; limits at `limits.rs:90-95`.
- **Mechanism:** each call takes a *global running* permit and then waits in its own plugin's queue. One plugin therefore pins 8 running plus 32 queued, that is 40 of the 64 global slots; two plugins exhaust them. A plugin can stay just under the 2 s timeout, for example with `http:fetch` to a slow server, so it never counts as a fault and the breaker never opens. Even a plugin with no capabilities can do this through `page.props`, which runs on every request.
- **Effect:**
  - Other plugins get `busy`. On `entity.T.access`, an error means deny (`access.rs:582`), so content returns 404; on `restrict_query` the query fails.
  - On skip-on-error hooks (`normalize_field` via `filter_isolated`, `load` via `filter`), a sanitising plugin is silently bypassed.
- **Confidence:** confirmed by reading.
- **Fix:**
  - Take the plugin's own gate first, then the global gate.
  - Run Notify and Observe deliveries off the request path with a short deadline.
  - Give each plugin a per-request time budget.
- **Test:** two plugins sleeping on `page.props` with 100 parallel requests; a third plugin's access hook must still be admitted.

**N5. `config.administer` reaches structure, plugin settings and plugin secrets.**
- **Where:** `admin/config.rs:162-177` checks only `CONFIG_ADMINISTER`; `entity/config.rs:305-366` applies every document. Export is at `admin/config.rs:98`.
- **Effect:**
  - Rewriting `bundle.*` deletes field data site-wide (`strip_removed_fields`), which is a `structure.administer` power.
  - Editing `plugin.<id>.*` changes, for example, a plugin's webhook URL, so data flows to the attacker through the plugin's granted `http:fetch`. No manifest schema runs on that value.
  - Export returns plugin API tokens in plain text.
- **Confidence:** confirmed (the sub-review traced it; I re-read the permission checks).
- **Fix:**
  - Compute the summary and require `structure.administer` for `bundle.*` changes and `plugin.administer` for `plugin.*` changes.
  - Leave `plugin.*` out of exports for users without `plugin.administer`.
  - Validate `plugin.*` values against the installed manifest.
- **Test:** a user with only `config.administer` importing an archive that drops a field gets 403, and the field data survives.

**N6. Changing email or status ends no sessions and invalidates no tokens.**
- **Where:** `corlith-auth/src/user.rs:484-523`. Only `store_password` bumps `credential_epoch` (`:953`).
- **Attack:** a stolen session cookie left unused while the account is blocked works again after unblock. Once reset is routed, a reset token in the *old* mailbox survives an admin changing the email; `email_verified_at` also survives.
- **Confidence:** confirmed for sessions; latent for tokens.
- **Fix:** when email or status changes, bump the epoch, delete `user_tokens` and clear verification on email change, in the same transaction.
- **Test:** block, unblock, then replay the old cookie and expect anonymous.

**N7. CLI config import deletes `system.module.*` markers, so the next boot re-grants `content.view_published` to `anonymous`.**
- **Where:** `cli/config.rs:32` calls `import_from_dir` and skips `config_transfer::stage`; `entity/config.rs:362-366`; `app.rs:617-626`; `system.rs:110-121`.
- **Effect:** an operator who imports a web export (which leaves the markers out by design) makes a private site public after restart.
- **Confidence:** likely; this is a sub-review trace that I did not fully re-trace.
- **Fix:** exclude site-local prefixes inside `ConfigStore::plan`.

**N8. Streaming model replies have no total cap.**
- **Where:** `ai/openai.rs:677-717`, `anthropic.rs:648-667`. Only each event is capped (8 MiB, `sse.rs:56`), the attempt timeout is 600 s, and the admin assistant uses an `unbounded_channel` (`admin/assistant.rs:229`).
- **Effect:** a hostile provider, or a man in the middle under `allow_insecure_http`, exhausts memory.
- **Confidence:** confirmed (sub-review).
- **Fix:** keep a running total against `MAX_REPLY_BODY` and cap `calls.len()`.

### Low

- **L6. Plugin response headers are appended, not normalised.** `admin/plugins.rs:655-657` appends every header, and `harden_response` checks only the *first* `content-type` (`manager.rs:1620-1623`). A plugin sending `application/json` then `text/javascript` makes browsers use the last one: a same-origin script gadget under `script-src 'self'`. A plugin can also set `cache-control: public` on per-user responses. Fix: refuse duplicate headers. Confirmed.
- **L7. Imported `system.site` is unvalidated.** `name: [1]` breaks `ctx.site()` and with it every page (`shared.rs:58`). Confirmed (sub-review).
- **L8. SSR.**
  - The breaker is global (`inertia/ssr.rs:142-148`), so one heavy page switches SSR off site-wide.
  - The head filter is a prefix denylist (`ssr.rs:77-96`): `<meta http-equiv=refresh>` passes, given a compromised render service.
  - HTML responses carry no `Cache-Control: private`.
- **L9. Dependencies.** An enabled plugin that pins `victim = "=1.0.0"` blocks every security upgrade of `victim` (`deps.rs:235-247`).
- **L10. Reference validation.** Error messages reveal the existence, type and bundle of entities the editor cannot view (`entity/service.rs:1004-1034`).
- **L11. Sign-ups.** Pending sign-ups are stored as `active` (`account.rs:376`).
- **L12. Reset timing.** The reset request leaks account existence through timing (`account.rs:243-257`). Latent: the flows are not routed yet.

## Part 3: Systemic observations

### Recurring mistakes

1. **The test encodes the symptom, not the invariant.**
   - H2 was fixed for grants and for administrator roles, but "never confer what you don't hold" was not applied to role assignment.
   - M5 was fixed in the reload path only.
   - L3 was closed by redefining the reported case as "by design".

   Each named test passes and the class survives.
2. **Fixes add side effects to shared primitives without checking their contracts.** The L5 re-read silently advanced the CAS cursor; the code even documents the hazard at `plugins.rs:463`.
3. **Error meaning depends on the hook kind and is not designed.** The same `busy` or `suspended` error means "deny" on access hooks, "veto" on presave, "skip" on `normalize_field` and `load`. Resource controls therefore become authorisation levers.
4. **Denylists for open-ended input:** sensitive field words, SSR head prefixes, forbidden Rust constructs.
5. **Permission descriptions drift from power.** `config.administer` is described as "change the site name and front page" but reaches structure and plugin secrets. Status-table claims are accepted on the strength of tests written by the same agent.
6. **Lifecycle replaces the running thing before the new thing is proven:** `stop` before `start`, NeedsReview replacing an active record, the pin stored on the replaceable record.

### Structural changes

1. **One authority-change gate.** Route every mutation of roles, role assignments, grants, config namespaces and plugin state, from admin, CLI, import or plugin host, through a single policy function with the monotonic rule "an actor confers only what it holds, and restricted permissions only if admin". Enumerate the entry points in a registry, and add a test that fails when a new writer bypasses the gate.
2. **Explicit, fail-closed failure semantics per hook class, plus per-plugin isolation.**
   - Every error, busy or suspended state maps to a documented outcome per class, with no "skip" for security-relevant classes.
   - Take the plugin's own gate first and run Observe asynchronously.
   - Stage candidate versions beside the running one and swap only after a successful start.
   - Keep trust pins in an append-only ledger separate from the active record.
3. **Adversarial fix verification.** For each finding, an independent agent writes the exploit test first and runs mutation checks (for example, revert the guard and require the test to fail), including the variant paths: CLI, import, plugin host, multi-instance.

## Not covered

- The new crates `corlith-jobs`, `corlith-mail`, `corlith-cache` and `corlith-media`.
- Wasmtime memory and table accounting (M3 memory claim), the kv quota and I4.
- The fuzz targets' coverage.
- Full frontend page-by-page prop review.
- The MySQL and SQLite behaviour of governance and step-up (mid-refactor).
- Sub-review findings marked "likely" were not all re-traced line by line.

## Status

Statuses revised on 2026-12-11 by the third review (`2026-12-11-third-review.md`), on evidence from reading the code.

Statuses below were re-derived on 2026-12-11 (remediation wave 2) from evidence only, using exactly four values: "fix written — exploit test `<name>`, mutation-checked; awaiting independent verification", "fix written — NOT mutation-checked", "open" and "disputed". "Mutation-checked" means the author reverted the guard and saw the named test fail, then restored it; no finding is verified until an independent reviewer confirms it. Earlier status text is condensed in the notes.

| ID | Title | Severity | Status | Notes |
|---|---|---|---|---|
| N1 | Plugin-state CAS defeated by the shared-state re-read (L5 regression) | High | fix written — exploit test `review2::n1_a_failed_install_never_advances_the_stale_cursor`, mutation-checked; awaiting independent verification | Kernel store: `plugin_state::peek_reads_without_adopting_the_state`; the third review found it holding |
| N2 | Any trusted publisher can stop, re-pin and version-squat another publisher's plugin | High | fix written — exploit test `plugin_ledger::t2_deleting_or_resetting_the_plugin_state_never_resets_a_pin`, mutation-checked; awaiting independent verification | Residuals (b)–(e) in the plugin crate (`review3::n2b_*`, `n2c_*`, `n2d_*`, `n2e_*`). Wave 2 (d): the kernel keeps the ledger in an insert-only `plugin_ledger` table; the database refuses updates and deletes (`plugin_ledger::the_ledger_table_refuses_updates_and_deletes`), an empty ledger beside plugin state is tampering (`an_empty_ledger_beside_plugin_state_is_tampering`), tripwire `only_inserts_reach_the_ledger`; all four backends; each mutation-checked. Key revocation through the admin and CLI: `security_critical::administrators_revoke_a_publisher_key_and_its_plugins_keep_denying`, `cli::security_critical_plugins_and_key_revocation` |
| N3 | Escalation through role assignment by non-admin `user.administer` holders | High | fix written — exploit test `authority_gate::t1_a_user_manager_cannot_take_over_a_privileged_account`, mutation-checked; awaiting independent verification | See third review T1 |
| N4 | Concurrency gate ordering lets one plugin starve others; deny-wins turns it into DoS | Medium | fix written — exploit test `review3::t4_anonymous_load_never_denies_an_administrator`, mutation-checked; awaiting independent verification | See third review T4, T5 |
| N5 | `config.administer` reaches bundle structure, plugin settings and plugin secrets | Medium | fix written — exploit test `config::n5_configuration_administrators_reach_only_their_namespace`, mutation-checked; awaiting independent verification |  |
| N6 | Email or status change ends no sessions and invalidates no tokens | Medium | fix written — exploit test `self_service::n6_account_changes_end_sessions_and_links`, mutation-checked; awaiting independent verification | Kernel: `authority_gate::n6_account_changes_through_the_gate_end_sessions` |
| N7 | CLI config import deletes module markers; next boot re-grants anonymous viewing | Medium | fix written — exploit test `cli::n7_a_cli_import_never_reinstalls_modules`, mutation-checked; awaiting independent verification | Wave 2 mutation check: making `config_transfer::administers` true for site-local documents makes the test fail ("anonymous viewing was not re-granted") |
| N8 | Streaming model replies have no total cap | Medium | fix written — exploit test `hostile_providers::n8_an_endless_text_stream_is_cut_at_the_reply_cap`, mutation-checked; awaiting independent verification |  |
| L6 | Plugin response headers appended, only first `content-type` checked | Low | fix written — exploit test `review3::l6_a_comma_list_content_type_never_reaches_the_browser`, mutation-checked; awaiting independent verification |  |
| L7 | Imported `system.site` is unvalidated (site-wide outage) | Low | fix written — exploit test `config::l7_imported_documents_must_match_a_registered_schema`, mutation-checked; awaiting independent verification | Wave 2: mutation-checked (schemas ignored → fails); test strengthened to store a malformed `system.site` and render the admin and a public page (removing the `site()` fallback → 500, fails) |
| L8 | SSR: global breaker, prefix denylist head filter, no `Cache-Control: private` | Low | fix written — exploit test `ssr::tests::l8_head_elements_outside_the_allow_list_are_dropped`, mutation-checked; awaiting independent verification | Also `breaker_opens_after_threshold_and_half_opens_after_cooldown`, `inertia::l8_pages_are_never_publicly_cacheable` |
| L9 | Exact-version dependency blocks another plugin's security upgrades | Low | fix written — exploit test `review3::t2_a_dependency_upgrade_never_lifts_another_publishers_restrictions`, mutation-checked; awaiting independent verification | See third review T2 |
| L10 | Reference validation reveals entities the editor cannot view | Low | fix written — exploit test `entities::entity_references_must_exist_and_match_type_and_bundle`, mutation-checked; awaiting independent verification | Wave 2 mutation checks: a distinct message for a missing entity, and one for another type, each make the test fail. Residual (open item): saving a reference to an entity the editor cannot view still succeeds |
| L11 | Pending sign-ups stored as `active` | Low | fix written — exploit test `self_service::t19_a_variant_address_cannot_rename_or_void_a_pending_sign_up`, mutation-checked; awaiting independent verification | Asserts the `pending` status |
| L12 | Password-reset request leaks account existence through timing (latent) | Low | open | The request path now queues through `corlith_mail::AccountRequests` (third review T12, `t12_reset_requests_write_the_same_for_known_and_unknown_addresses`), but the kernel does not serve sign-up and reset yet (open item); not re-verified for the auth crate's own path |
