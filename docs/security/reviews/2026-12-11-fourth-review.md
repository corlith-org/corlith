# Fourth-pass security review — 2026-12-11

**Scope.** Five parts:
- **Part 1:** whether the authority gate (`corlith_kernel::governance`) is actually a gate.
- **Part 2:** plugin trust and lifecycle after the rework.
- **Part 3:** the AI build path.
- **Part 4:** the fixes in the four new crates (media, cache, jobs, mail).
- **Part 5:** a verdict for the owner.

**Nature of the review.** This was a read-only code review. Nothing was built, compiled, tested or run, no containers were started, and no repository file was changed during the review. Comments, documentation, test names and the earlier reviews' status tables were treated as unverified claims.

**Provenance of findings.**

| Re-read by the fourth reviewer | Taken from read-only sub-reviews |
|---|---|
| All of Part 1: `governance.rs` end to end, every caller of the gate, the witness (`corlith-auth/src/gate.rs`), the tripwire (`tests/authority_writers.rs`), config namespaces (`config_transfer.rs`), the self-service flows (`corlith-auth/src/account.rs`), the admin plugin routes, permission declarations, Cargo feature wiring | Plugin trust and admission: F6, F7, the start probe and disable-confirmation items, and the ledger and revocation rows of the claims table |
| The key lines of F1 (`manager.rs:1160-1172`, `:3242-3273`; `kernel/plugins.rs:1257-1263`), F3 (`source.rs:29-52`, `:225-274`) and F5 (`kernel/plugins.rs:1205-1236`; `invoker.rs:195-225`) | AI build path: the container, manifest, lockfile and dependency verdicts, and the serde_derive behaviour behind F3 |
| F2, F8 and F9 (my own findings) | New crates: F4, and the F10 media, cache and jobs items |

---

## Executive summary

**Method.** I read `governance.rs` end to end, the gate's callers, the witness, the tripwire, the config-namespace code and the self-service flows myself. Three read-only sub-reviews covered plugin trust and admission, the AI build path, and the four new crates. I re-checked the key lines behind their top findings (marked "re-read" below). I edited nothing, built nothing and touched no containers.

- **The authority gate holds for what it covers:** accounts, credentials, roles, grants, config import and key revocation.
  - Every writer takes the lock, reads its authority fresh inside the transaction and audits in the same transaction.
  - The T1 takeover class is closed.
  - `operator()` and `system()` are only reachable from the CLI and from startup or the installer.
- **The gate's boundary is the problem.** Plugin lifecycle, capability consent, plugin settings and bundle definitions sit outside it. None of them are audited, and none apply "confer only what you hold".
- **The plugin trust rework repeats the old pattern (F1, High).** An upgrade that *adds* restriction hooks is staged. One that *drops* them, or drops the write capability that gives them force, is classified as not critical and auto-activates. So under the default mode a compromised publisher key still removes restrictions on every site.
- **The AI build path mostly holds.** Manifest, lockfile, dependencies, container flags and the absence of a host fallback all hold. One real gap: serde attribute strings are compiled as code but never walked (F3).

## Claims table (Parts 1–4)

| Claim | Verdict | Evidence | What remains exploitable |
|---|---|---|---|
| T1: a limited actor cannot change accounts beyond its reach | Holds | `governance.rs:901-923`; called in update/status/password/delete (`:1030,1117,1158,1179`) with the target's roles read under the lock | Nothing found |
| N3 residual: limited role delete/update | Holds | `beyond` `:879-897`, `:1483,1538` | — |
| Every authority writer runs under the lock | Holds for accounts, roles and grants | CLI `role.rs:43`, `user.rs:83-126`; `access.rs:505-531`; `system.rs:247`; `app.rs:687` | Plugin lifecycle and bundle create/update are outside it (F2) |
| No request path reaches `operator()` or `system()` | Holds | Only callers: `corlith-cli/*`, `app.rs:687`, `system.rs:247` | — |
| `token_holder()` does only what the token warrants | Holds | `account.rs:205-241` (pending→active only; blocked stays blocked), `:295-316` (active only) | — |
| Witness: only the gate can mint | Incomplete as a control | `gate.rs:40-47`; `governance.rs:164-170,577` | `ctx.db` and `GovernanceLock::db()` are public, so raw SQL needs no witness. If anything claims the mint first, `let _ =` makes every later gated change fail: a lockout, not an escalation. The `testing` feature is dev-only and resolver 3 keeps it out of release (holds). |
| The tripwire catches bypasses | Incomplete: a substring regex | `authority_writers.rs:91-137` | F8 |
| The audit log is complete and tamper-evident | Incomplete | `system.rs:96-109` (no triggers, no hash chain) | F9 |
| Config namespaces are partitioned by permission | Holds | `config_transfer.rs:97-139,354-423`; re-checked under the lock (`governance.rs:1748-1755`) | Plugin settings are checked before the lock (`:1749`): a small TOCTOU |
| `install_gate` cannot be changed at runtime | Holds | It lives in the settings file (`settings.rs:178`, `app.rs:644`) | — |
| `stage_security_critical` stages critical upgrades | **Wrong** | Classification looks only at the new manifest (`manager.rs:1160-1172`, re-read); `StagingGate` `plugins.rs:1257-1263`; `widened_surface` flags only additions (`manager.rs:3242-3273`) | F1 |
| Key revocation is admin-only, permanent and stops installed code | Holds, with gaps | `governance.rs:1682-1708`; signer re-checked on approve/enable/activate | Not atomic with its audit record. Stubs are built from the last restriction set (F7). Revocations are erased if the ledger is emptied (F6). |
| Ledger is insert-only | Holds against code paths; not against the app's own DB credentials | `system.rs:125-174` | F6 |
| Principal class cannot be influenced by the client | Holds | Derived from the resolved session (`principal.rs:120`, `access.rs:771`), per sub-review | — |
| Cached decisions never outlive a change | Wrong for entity changes across instances | `plugins.rs:1212-1234` clears only the local process; `invoker.rs:205-209` serves a stale *allow* on any failure (re-read) | F5 |
| Start probe prevents broken swaps | Weak | `runtime/mod.rs:496-518`: a fixed `{}` payload | A publisher can pass the probe, then trap on demand for a site-wide denial |
| AI path: manifest and lockfile always generated | Holds | `policy.rs:263-290`; `read.rs:58-71`; `write.rs:62` | — |
| AI path: source walker | Incomplete | `source.rs:29-52,225-274` (literals skipped; re-read) | F3 |
| AI path: container and no host fallback | Holds | `assistant.rs:228-282`; output is 32 MiB of stdout bytes and no tar is extracted on the host; a missing Docker is a config error | The image tag floats and `ai build` skips `self_test` (Low) |
| AI-built output is not treated as more trusted | Holds | No AI or draft references in `corlith-plugin` or `cli/plugin.rs` | — |
| T6, T10, T13, T14, signed URLs | Hold (sub-review) | `image.rs:814`, `upload.rs:382-389`, `scan.rs:95-114`, `signing.rs:146-166` | Limiter defaults (M1) |
| T7, T8, T18, `claim_effect` | Hold (sub-review) | `job.rs:304-327`, `queue.rs:428-479`, `cache.rs:448,691`, `metadata.rs:146` | J1, C1, C2 |
| T12: equal request-path writes for known and unknown addresses | Holds, but mail throttling was lost | `mail/notifier.rs:245-303` | X1 (F4) |

## New findings

### High

**F1. A security-critical plugin's upgrade removes its own restrictions and auto-activates.**
- **Where:** `corlith-plugin/src/manager.rs:1160-1172`, `:3242-3273`; `kernel/src/plugins.rs:1257-1263`.
- **Attack:** the attacker holds the pinned publisher key, or is the publishing agent. Tenancy plugin `t` 1.0 has `access` and `restrict_query` hooks and `entity:write:content`. The attacker ships `t` 1.1, signed with the same key, that either drops those hooks or drops the write capability (the hooks then become observe-only, per `hook_policy.rs:1092`). Either way:
  - `security_critical` is false;
  - no hook, route or capability is *added*, so there is no review reason;
  - the gate answers `Auto` and the version swaps in on every site.
- **Gain:** cross-tenant reads site-wide, with no admin action.
- **Why the checks miss it:** classification never looks at the previous version or `previous.restrictions`.
- **Knock-on (F7):** revoking the key afterwards stubs from the now-empty restriction set. Rollback is refused because the old versions carry the same revoked signer (`manager.rs:1991`). The site cannot get its restrictions back.
- **Confidence:** confirmed by reading the full path.
- **Fix:** treat an upgrade as critical if the old or the new version is critical. In every mode, make "restrictions removed" (old minus new) a review reason. Keep the union of recent restriction sets as stub material.
- **Exploit test:** enable `t` 1.0; install `t` 1.1 without the hook, and a second variant without the write capability. Each must be staged, and an anonymous visitor must still get 404 on the restricted node.

### Medium

**F2. Plugin trust and capability consent bypass the gate and the audit log.**
- **Where:** `admin/src/plugins.rs:474-857`. Install, approve, enable (with granted capabilities), disable, activate, rollback and settings check only `admin(PLUGIN_ADMINISTER)`. Of all of these, only key revocation is audited or uses step-up. `WRITERS` (`governance.rs:140-159`) does not list them. Bundle create/update (`access.rs:466-487`) is also unaudited.
- **Attack:** a non-admin holding only `plugin.administer` (restricted, but routinely delegated), or a hijacked session of one, enables an installed registry plugin with `entity:read:content` and `http:fetch:<host>`, or `entity:write:content`. They have conferred read and write on all content, unpublished included, which they do not hold. Nothing goes into `authority_audit`. No password is re-entered.
- **Confidence:** confirmed by reading.
- **Fix:**
  - Route plugin lifecycle and consent through `governance`, with an audited record per change.
  - For a limited actor, refuse capabilities beyond what it holds (`entity:*:<type>` needs the matching type permissions), or make capability grants admin-only.
  - Require step-up for enable and approve.
- **Exploit test:** a user with only `plugin.administer` enables a plugin with `entity:read:content`. Expect 403, or with the gate an audit row of action `plugin.enable`.

**F3. AI drafts get code past the token walker inside serde attribute strings.**
- **Where:** `corlith-ai/src/source.rs:29-52` (`serde` is allow-listed), `:270` (literals are skipped).
- **Attack:** `#[serde(crate="corlith_plugin_sdk::serde", from="[u8; { macro_rules! m{()=>{compile_error!(include_str!(\"/etc/passwd\"))}} m!(); 0 }]")]`. serde_derive parses `from`, `into`, `try_from`, `bound`, `with`, `default` and `skip_serializing_if` strings as code, and rustc expands them. That gives `include_str!` of any container path, `macro_rules!`, `env!`, and `/dev/zero` hangs.
- **Exfiltration:** `compiler_messages` (`assistant.rs:693-716`) feeds the error text back to the model or the operator.
- **What still holds:** `unsafe` stays forbidden, and the image holds no secrets. The risk grows if an operator builds a draft in the dev container, which mounts the repo (`compose.yaml:130-140`).
- **Confidence:** confirmed by reading (the serde behaviour comes from serde_derive's sources, per the sub-review).
- **Fix:** allow-list serde keys. Require code-bearing values to match a plain `path::to::fn` pattern, or refuse `bound`, `from`, `into`, `try_from` and `remote`. Also parse every string literal inside `serde(...)` and walk it.
- **Exploit tests:** the three variants above must fail `verify_draft`. An end-to-end `CompileCheck` component must not contain `root:x:`.

**F4. The mail request path has no throttle (latent: mail is not wired).**
- **Where:** `mail/notifier.rs:245-303`. The T12 fix moved the auth per-address and per-IP throttle into the worker, which discards its `Throttled` result. `queue.rs:67`: module producers have no quota. Succeeded rows are kept 24 h.
- **Abuse:**
  - One IP sending reset requests for distinct random addresses writes one job row per request: about 86 M rows a day at 1k req/s.
  - Setting a quota would let an attacker fill it and lock everyone out of resets.
  - A victim's inbox is still bounded at about 6 messages an hour (3 resets plus 3 sign-up notices).
  - Sign-up verification spam to arbitrary addresses hits the global 600/min cap, which then defers legitimate resets.
- **Fix:** an address-independent per-IP limiter before enqueue; a default producer quota with per-IP admission; a separate budget for verification mail.
- **Test:** 10k distinct-address requests from one IP must not create 10k rows, and another IP must still be admitted.

**F5. Cross-instance stale allows, extendable on purpose.**
- **Where:** `kernel/plugins.rs:1212-1234` (entity saves clear only the local cache; the shared epoch moves only on governance and plugin-settings changes); `invoker.rs:205-209` (any failure serves a cached decision up to 60 s old, allows included).
- **Attack:** a membership is removed on instance A. On instance B the user keeps the cached allow. The user then exhausts their own principal-class budget so the plugin fails, and keeps receiving the stale allow for up to 60 s.
- **Confidence:** confirmed by reading.
- **Fix:** move the shared epoch on entity save/delete inside the transaction. Stale-on-failure may only ever return a deny.
- **Test:** two `App` instances; on A, change a membership entity; on B, force a budget failure; B must deny.

**F6. The ledger can be overridden (needs the app's DB credentials, or a restored backup).**
- **Pin injection through the state row.** `open` (`manager.rs:630-667`) appends pins found in the mutable `plugin_state` row to the ledger, and the last pin wins (`state.rs:220-222`). An UPDATE that injects a pin therefore becomes permanent at the next boot.
- **Triggers do not stop the app's own credentials:**
  - SQLite `INSERT OR REPLACE` deletes rows without firing delete triggers unless `recursive_triggers` is on;
  - MySQL has no TRUNCATE guard (`Sql::Skip`, `system.rs:168-172`);
  - every backend allows DROP or DISABLE TRIGGER.
- **Emptying the ledger** holds every plugin (a site-wide denial) **and erases all revocations**, because `revoked_keys` is rebuilt from the ledger.
- **Confidence:** likely (pin injection and the revocation rebuild were confirmed by the sub-review; the per-backend behaviour comes from database documentation).
- **Fix:**
  - Never migrate pins or bindings from the state row once the ledger exists.
  - Run with a low-privilege runtime DB role.
  - Anchor a ledger hash chain head in settings.
  - Mirror revocations into settings.
- **Test:** inject a pin into `plugin_state`, reboot, and a package from the other publisher must still be treated as a publisher change.

**F7. Revocation strands the site with no safe version.**
- **Where:** `manager.rs:782-813`, `:1991`.
- **Detail:** see F1. After a restriction-dropping upgrade, revoking the key builds stubs from the last (empty) restriction set, and rollback is refused because every earlier version carries the same revoked signer.
- **Confidence:** confirmed by the sub-review.
- **Fix:** keep the union of restrictions seen in recent versions as stub material; allow per-version revocation ("revoke versions after X").

### Low

**F8. The tripwire is a substring scan with blind spots.**
- **Where:** `authority_writers.rs:91-100`.
- **Truncation:** scanning stops at the first column-0 `#[cfg(test)]`, even when production code follows. `xtask/src/main.rs:167` hides lines 167–1293 from the scan.
- **Call shapes it misses:**
  - `UserService::set_password(&svc, …)` (UFCS);
  - a binding not named `roles`/`users` (`let r=&ctx.roles; r.grant(`);
  - `.grant` and the opening paren on separate lines;
  - `Alias::new("users")`;
  - any write through the public `ctx.db` or `GovernanceLock::db()`.
- **Fix:** strip `#[cfg(test)]` items using a `syn` parse. Mark the raw mutators and the `users`/`roles` table constants `pub(crate)`, exposing only gate functions. Scan for table names at the AST level.

**F9. The audit log can be forged or suppressed by anyone with DB write access.**
- **Where:** `system.rs:96-109`: no append-only triggers and no chain.
- **Gaps:** plugin lifecycle, capability consent, plugin settings (API secrets included) and bundle definitions are not recorded. The key revocation record is written separately from the revocation (`governance.rs:1682-1708`). The record holds no IP or session id.
- **Fix:** add the ledger-style triggers and a hash chain, plus F2.

**F10. Further Low items (each Low).**
- **F10a.** Media limiter defaults: `running == per_requester == 2`, and all anonymous uploads share one requester (`media/work.rs:41-49`), so anonymous uploads hold every slot.
- **F10b.** The media wall-clock deadline is not enforced inside codec compute (`image.rs:253-292`).
- **F10c.** `CacheBin::snapshot()` is public, so a late snapshot reintroduces T8 (`cache.rs:448`).
- **F10d.** `langcode` and `theme` are public-safe but emit no `Vary` (`metadata.rs:146-179`).
- **F10e.** Jobs has no producer→job-type allow-list, so a package producer could enqueue `mail.send` (`queue.rs:440`).
- **F10f.** `ProducerMint` can be minted more than once (`queue.rs:180-198`; trusted code only).
- **F10g.** Disable confirmation is bound to hook names, not to a version or digest (`kernel/plugins.rs:704-706`).
- **F10h.** `ai build` skips `self_test`, and the image tag floats (`ai.rs:227-242`, `assistant.rs:203`).

## Part 5 — Verdict for the owner

**(a) Status of prior findings.**
- **Closed** (the fix holds under adversarial reading):
  - T1 and the N3 residual;
  - "writers outside the lock";
  - T3 manifest/lockfile half;
  - T6, T7, T8, T10, T12 (request-side equivalence), T13, T14, T18;
  - the closed-bus deny;
  - principal-class derivation (T4 input).
- **Open or incomplete:**
  - T2/N2 invariant ("restrictions never disappear without an admin"): reopened by F1;
  - decision-cache staleness: F5;
  - ledger append-only against the app's credentials: F6;
  - T3 source half: F3;
  - L3 and L12 (as the authors list them).
- **Newly broken:** mail throttling, a regression of the T12 fix (F4).
- **Not verified:** T5, T9, T11, T15, T16, T17, T19, and T4 under load.

**(b) Has the pattern changed?** Partly. For accounts and roles, the fixes now enforce an invariant through one choke point. That is real progress, and I could not break it. In the plugin-trust domain the old pattern persists. The staging rule covers the reported delta ("new hooks") but not the invariant ("the restriction set never shrinks without review"). The authority invariant also stops at the gate's edge: capability consent is a grant of authority and is not treated as one.

**(c) Needs a human security engineer or a design decision before public release:**
1. **Automatic-upgrade trust model.** Even with F1 fixed, a key holder ships arbitrary new code within existing grants (for example `http:fetch` exfiltration from any non-critical plugin) to every site immediately. Decide between registry-side review, a transparency log, or staged rollout with a soak period.
2. **Whether plugin capability consent is an authority change.** Admin-only, or bounded by what the holder holds, and gated and audited (F2).
3. **Database privilege separation.** A runtime role without DDL, TRUNCATE or DELETE on the ledger and audit tables, and an external anchor for both (F6, F9).
4. **Whether the Rust-level witness is meant as a security boundary.** Today native modules and anything holding `ctx.db` are fully trusted. Document that, or make the raw layer crate-private.
5. **The AI walker's attribute handling (F3).** It needs review by someone who knows serde_derive's and rustc's expansion surface.

**(d) Wire the new crates in now?**
- **media: No** until the limiter defaults are fixed so anonymous uploads cannot take every slot (M1, F10a). Otherwise sound.
- **cache: Yes**, provided the kernel uses only a closure-style `get_or_render` that takes the snapshot itself (C1, F10c), and `langcode`/`theme` are made public only when URL-derived (C2, F10d).
- **jobs: Yes for native modules. No for package producers** until a per-producer job-type allow-list exists (J1, F10e).
- **mail: No.** The request path needs an address-independent per-IP limiter and a producer quota first (F4).

## Not covered

- Wasmtime memory/table accounting; the 0.1 adapter.
- T4 and T5 admission internals beyond the sub-review.
- Behaviour of a bundle-deleting import when entities still exist.
- Login/session code; mail TLS.
- No tests or mutation checks were run (forbidden for this review).

## Design decisions for the project owner

1. **How plugin code updates are trusted.** Under the default `stage_security_critical` mode, an upgrade from the pinned key that is not classified critical activates on every site immediately. Even once F1 is fixed, that means arbitrary new code within the plugin's existing grants. Decide between:
   - registry-side review;
   - a transparency log;
   - staged rollout with a soak period;
   - per-site approval for any plugin holding `http:fetch` or `entity:*` capabilities.
2. **Whether granting plugin capabilities is an authority change.** Choose one:
   - make capability grants administrator-only;
   - or bound them by what the granting actor holds (`entity:*:<type>` needs the matching type permissions).

   Either way, route plugin lifecycle and consent through the authority gate with audit records and step-up (F2).
3. **Database privilege separation.** Decide whether the application runs with a database role that lacks DDL, TRUNCATE and DELETE on the publisher ledger and the audit table. Also decide whether the ledger head and the revocations are anchored outside the database, in settings (F6, F9).
4. **Whether the Rust-level witness is a security boundary.** If it is, make the auth crate's raw mutators and the authority table names crate-private, and stop exposing `ctx.db` and `GovernanceLock::db()` to other crates. If it is not, document that native modules and any holder of a database handle are fully trusted (F8).
5. **The AI build source policy.** Decide whether serde attributes are allowed in drafts at all. If they are, have their accepted keys and values reviewed by someone who knows serde_derive's and rustc's expansion surface (F3).

## Status

Statuses use the same values as the earlier reviews. No finding below has a fix yet.

Updated 2026-12-13 with the verdicts of the fifth-pass review (`2026-12-13-fifth-review.md`), which judged the fixes at commit `1ebc5f8`.

| ID | Title | Severity | Status | Proving exploit test |
|---|---|---|---|---|
| F1 | A security-critical plugin's upgrade removes its own restrictions and auto-activates | High | fix written — exploit test `review4::f1_dropping_restriction_hooks_is_staged_in_every_gate_mode` (also `f1_dropping_the_write_capability_is_staged`, `f1_narrowing_a_restrictions_scope_is_staged`, `f1_dropping_security_critical_is_staged_and_the_gate_sees_it_critical`, `f1_rollback_never_drops_restrictions_silently`, `f1_approving_never_removes_restrictions_the_review_did_not_list`), failed first, mutation-checked; incomplete — see fifth review V2 (also V10); closed for manifest-visible changes | Plugin crate: restriction-set diff (`corlith_plugin::restriction`) on install, activate, rollback, approve, recovery; kernel must show `removed_restrictions` |
| F2 | Plugin trust and capability consent bypass the gate and the audit log | Medium | fix written — exploit test `f2_a_plugin_administrator_cannot_confer_what_it_does_not_hold`, failed first, mutation-checked; incomplete — see fifth review V3 | `corlith-admin/tests/plugin_authority.rs` (also `f2_an_administrators_enable_needs_the_password_and_is_audited`, `f2_every_plugin_route_is_audited`, `f2_bundle_definition_changes_are_audited`); `corlith-cli/tests/cli.rs` `f2_cli_plugin_lifecycle_is_audited_as_the_operator` |
| F3 | AI drafts get code past the token walker inside serde attribute strings | Medium | fix written — exploit test `f3_the_reviewers_serde_variants_are_refused`, failed first, mutation-checked; not verified by fifth review (attribute policy holds on reading; build report and diagnostics not re-read) | `corlith-ai/tests/attribute_code.rs` (`f3_the_reviewers_serde_variants_are_refused`, `f3_code_in_attribute_strings_is_refused_wherever_it_is_written`, `f3_an_included_source_file_is_checked_the_same_way`); `corlith-kernel/tests/assistant_checks.rs` (`f3_container_file_contents_never_reach_the_diagnostics`, `f3_an_unchecked_build_cannot_exfiltrate_through_diagnostics`); `corlith-kernel/src/assistant.rs` (`f3_compiler_output_never_carries_file_contents`) |
| F4 | The mail request path has no throttle (latent) | Medium | fix written — exploit test `corlith-mail review4::f4_one_client_cannot_flood_the_request_queue` (also `f4_one_ipv6_prefix_is_one_client`, `f4_verification_spam_cannot_defer_a_reset`, `f4_sign_up_notices_cannot_use_up_a_victims_reset_allowance`, `f4_succeeded_mail_jobs_are_pruned_within_an_hour`), failed first, mutation-checked; incomplete — see fifth review V6 | |
| F5 | Cross-instance stale allows, extendable on purpose | Medium | plugin side: fix written — exploit test `review4::f5_a_failed_call_never_serves_a_cached_allow` (also `f5_decisions_never_outlive_a_shared_epoch`, unit `admission::tests::f5_the_decision_key_covers_every_delivered_component`), failed first, mutation-checked; verified closed by fifth review | Kernel side: fix written — exploit test `f5_an_entity_change_on_one_instance_reaches_the_other_at_once` (`corlith-admin/tests/decision_cache.rs`, two instances, all four databases), failed first, mutation-checked; verified closed by fifth review (its write serialisation is fifth review V5) |
| F6 | The ledger can be overridden with the app's DB credentials or a restored backup | Medium | plugin side: fix written — exploit test `review4::f6_a_pin_injected_into_the_state_row_never_becomes_permanent` (also `f6_revocations_survive_an_emptied_ledger`, `f6_the_ledger_chain_and_its_anchor_detect_tampering`), failed first, mutation-checked; incomplete — see fifth review V4 | Kernel side: fix written — exploit test `f6_an_emptied_ledger_does_not_erase_a_revocation` (also `f6_the_runtime_role_cannot_rewrite_history`, `corlith-cli/tests/cli.rs`), failed first, mutation-checked; incomplete — see fifth review V4 |
| F7 | Revocation strands the site with no safe version | Medium | fix written — exploit test `review4::f7_a_revoked_publisher_keeps_denying_what_its_versions_restricted` (also `f7_incident_bad_upgrade_revoke_recover`), failed first, mutation-checked; verified closed by fifth review (recovery preconditions: fifth review V9) | Kernel must expose `recover_version` as an audited action |
| F8 | The tripwire is a substring scan with blind spots | Low | fix written — exploit test `f8_the_scanner_sees_every_call_shape`, failed first, mutation-checked only by the exploit test itself; not verified by fifth review | `corlith-kernel/tests/authority_writers.rs`; `corlith-kernel/tests/gate_mint.rs` `f8_claiming_the_mint_first_cannot_lock_the_gate_out` |
| F9 | The audit log can be forged or suppressed by anyone with DB write access | Low | fix written — exploit test `f9_the_database_refuses_to_change_or_delete_audit_records`, failed first, mutation-checked; incomplete — see fifth review claims table (F9 row: the runtime role can append forged chained records; no external anchor) | also `f9_audit_verify_detects_tampering`, `f9_audit_verify_detects_a_deleted_record` (CLI), `f9_audit_records_carry_the_address_and_session` (admin) |
| F10a | Media limiter defaults let anonymous uploads hold every slot | Low | fix written — exploit test `corlith-media review4::f10a_anonymous_uploads_cannot_hold_every_slot` (also `f10a_derivative_generation_cannot_hold_every_slot`, `f10a_one_anonymous_client_does_not_block_the_others`, `f10a_default_limits_reserve_capacity`), failed first, mutation-checked; not verified by fifth review | |
| F10b | Media wall-clock deadline not enforced inside codec compute | Low | fix written — exploit test `corlith-media review4::f10b_a_costly_image_cannot_hold_a_slot_past_its_deadline` (also `f10b_a_jpeg_with_very_many_scans_is_refused_up_front`), failed first, mutation-checked; not verified by fifth review | |
| F10c | `CacheBin::snapshot()` is public; a late snapshot reintroduces T8 | Low | fix written — exploit tests: the `compile_fail` examples in `corlith-cache/src/cache.rs` (snapshot, set, `Entry`, backend) and `review4::rendering::f10c_a_page_rendered_across_an_invalidation_is_not_served`; failed first (compiled), mutation-checked; verified closed by fifth review | |
| F10d | `langcode` and `theme` contexts are public-safe but emit no `Vary` | Low | fix written — exploit test `corlith-cache review4::f10d_language_and_theme_of_unknown_source_are_private` (also `f10d_header_cookie_and_session_sources_set_the_headers`), failed first, mutation-checked; verified closed by fifth review | |
| F10e | No producer→job-type allow-list in jobs | Low | fix written — exploit test `corlith-jobs review4::f10e_a_package_cannot_enqueue_a_core_job_type` (also `f10e_a_module_enqueues_only_its_granted_types_and_queues`), failed first, mutation-checked; incomplete — see fifth review V11 (holds for package producers) | |
| F10f | `ProducerMint` can be minted more than once | Low | fix written — exploit test `corlith-jobs review4::f10f_a_second_mint_cannot_produce_for_this_jobs_system`, failed first, mutation-checked; verified closed by fifth review | |
| F10g | Disable confirmation not bound to a version or digest | Low | plugin side: fix written — exploit test `review4::f10g_confirmation_binds_the_version_and_digest_shown`, failed first (interface absent), mutation-checked; verified closed by fifth review (kernel adopted it) | Kernel must adopt `disable_confirmed` / `uninstall_confirmed` |
| F10h | `ai build` skips `self_test`; the build image tag floats | Low | fix written — exploit test `f10_ai_build_self_tests_the_image_first`, failed first, mutation-checked; not verified by fifth review | `corlith-cli/src/ai.rs` (`f10_ai_build_self_tests_the_image_first`); `corlith-kernel/tests/assistant_checks.rs` (`f10_a_retagged_image_is_refused`, `f10_an_unexpected_digest_is_refused`) |
