# Fifth-pass security review — 2026-12-13

**Scope.** Commits `af1337e` (the fourth review's fixes, F1–F10), `6110106` (plugin review, recovery, soak period and probation exposed in the kernel, admin, CLI and frontend) and `1ebc5f8` (background jobs and the page cache wired into the kernel), on branch `foundation` at HEAD `1ebc5f8`.

**Nature of the review.** This was a read-only code review. Nothing was built, compiled, tested or run, no containers were started, and no code was changed. Comments, documentation, test names and earlier status tables were treated as unverified claims.

---

## Executive summary

This was a read-only review of `af1337e`, `6110106` and `1ebc5f8`. I built nothing, ran nothing and edited nothing.

- **Plugin-crate fixes for F1, F5 and F7 hold** for everything a manifest can show. That covers dropped hooks, a narrowed scope, a dropped write capability and a dropped `security_critical` flag, on every manager path: install, approve, activate, rollback, recover, probation and promotion. I tried enabling with a narrower grant and it is impossible: `check_grant` requires the grant to equal the manifest's request exactly (`manager.rs:4218-4243`).
- **The invariant can still be broken from outside the plugin.** Renaming a bundle silently disables a plugin's bundle-scoped restrictions (V2).
- **The weakest guard sits on the most dangerous action.** Disable and uninstall, which remove restrictions, need no step-up and are open to limited administrators (V3).
- **The Sonnet soak period does not work against its stated attacker.** A stolen key or a compromised publishing agent can backdate the signed publication time, so the default 24 h soak is skipped (V1, High).
- **The Sonnet jobs and cache wiring is functionally sound for confidentiality.** But the F5 epoch fix now funnels every entity write in the site through the authority gate's lock row (V5).
- **F6 is fixed only for the reported path.** Pins and exemptions can still be injected by appending to the ledger table itself, which the hardened role still allows (V4).

## Claims table

| Claim | Verdict | Evidence | What remains exploitable |
|---|---|---|---|
| F1: restriction set never shrinks without review (manifest axes) | Holds | `restriction.rs:28-53`; `manager.rs:1700-1706` (old ∪ new is critical), `:2231-2251`, `:2992-3001`, `:1899-1901`, `:4081-4114` | Not covered: a hook kept whose handler now always allows; plugin settings or KV that switch enforcement off; bundle rename (V2). Priority is ignored, which is fine because access is deny-wins (`access.rs:31`). |
| F1: `removed_restrictions` shown = what is decided | Incomplete | `review()` uses `record.restrictions` (`manager.rs:3284-3286`), which is stale after an upgrade or activation while the plugin is Disabled (`:1723`, `:3089`) | Display and acknowledgement can be wrong (V10) |
| F7: stubs from the union; recovery | Holds | `state.rs:410-418`; `manager.rs:1401-1405`, `:2700-2723` | Recovery preconditions are enforced in the UI only (V9) |
| F5: stale-on-failure never allows | Holds | `invoker.rs:207-224` | — |
| F5: key completeness, shared epoch | Holds | key = scope+hook+delivered payload (`invoker.rs:178`); per-request `sync_decisions` (`kernel/plugins.rs:511-530`); entity marker (`app.rs:684-688`, `entity/storage.rs:427-429`); bundle writes go through the gate | A plugin's own KV writes do not move the epoch: ≤5 s stale allow (Info). Job workers never call `sync_decisions`. |
| F6: pins cannot be injected | **Incomplete** | State-row path closed; ledger append is still allowed (`harden.rs:14-15`; `state.rs:596-651` accepts any chained suffix) | V4 | Ledger pin and exemption injection by appending (F6 variant) | Medium | fix written (plugin crate) and adopted in the kernel (`plugins.ledger_key`, adoption through the gate at start, warnings on the plugins page and in `plugin list`, `plugin ledger-key generate`) — exploit tests `v4_an_appended_pin_is_not_trusted_when_the_ledger_is_keyed` (plugin crate) and `v4_a_ledger_row_inserted_into_the_database_is_not_trusted_after_restart` (kernel, failed first as the setting did not exist; shown failing again by ignoring the key), mutation-checked; awaiting independent verification | `v4_an_appended_pin_is_not_trusted_when_the_ledger_is_keyed`, `v4_a_ledger_row_inserted_into_the_database_is_not_trusted_after_restart`, `v4_configuring_the_key_adopts_the_ledger_through_the_gate_once` |
| F9: audit append-only and chained | Holds against application-level actors; incomplete against DB credentials | `audit.rs:209-247` (unkeyed SHA-256), `:398-400` (no external head) | The runtime role can append correctly chained forged records, or unchained "historical" ones dated before the chain started (`:506-523`) |
| F2: plugin lifecycle gated and audited | Mostly holds | `governance/plugins.rs:288-704` | V3 | Removing restrictions (disable/uninstall) needs no step-up and is open to limited actors | Medium | fix written — exploit test `v3_a_limited_actor_cannot_remove_a_security_critical_plugins_restrictions`, failed first, mutation-checked; awaiting independent verification | `v3_a_limited_actor_cannot_remove_a_security_critical_plugins_restrictions`, `v3_an_administrator_needs_the_password_to_remove_a_security_critical_plugin` |
| F2: capability↔permission mapping | Holds | `:84-112`, `:169-228` | — |
| F3: attribute allow-list, serde keys, restricted types | Holds on my reading | `source.rs:70-180`, `:579-605`, `:612-674` (attribute bodies, `cfg_attr` and macro inputs all walked; `#` is detected anywhere) | Not exhaustively proven against the rustc expansion surface; diagnostics sanitisation not re-read |
| F4: per-client admission | **Incomplete** | `mail/admission.rs:59-80` | V6 | Global mail admission ceiling allows a site-wide reset lockout (latent) | Medium | fix written — exploit test `v6_one_network_cannot_lock_everyone_out_of_password_resets`, failed first, mutation-checked; awaiting independent verification | `v6_one_network_cannot_lock_everyone_out_of_password_resets`, `v6_a_reached_ceiling_still_admits_each_recipients_first_request` |
| F8 | Not re-verified | — | — |
| F10a, F10b | Not verified | — | — |
| F10c, F10d | Hold | `pages.rs:393-401` (closure only); `PageRequest` answers no langcode or theme, so such output is not cached (`:252-262`) | — |
| F10e, F10f | Hold for packages; moot between modules | `kernel/jobs.rs:289,304-310` | V11 | Jobs confinement and job-action audit | Low | fix written — exploit test `v11_a_job_action_is_audited_before_it_runs`, failed first, mutation-checked; awaiting independent verification (and `v11_the_shared_context_offers_no_producer_lookup_by_name`) | `v11_a_job_action_is_audited_before_it_runs`, `v11_the_shared_context_offers_no_producer_lookup_by_name` |
| F10g | Holds | `manager.rs:2562-2591`; `kernel/plugins.rs:732-761`, under the gate lock | — |
| P2: acknowledgement enforced on every removing path | Holds | enable/approve: `governance/plugins.rs:363-364,411-415`; activate/rollback stage; recover needs `accept_removed`; promote re-runs install | Built on stale data in the V10 case |
| P2: digest-bound disable/uninstall vs concurrent upgrade | Holds | Upgrades and `maintain` take the same lock; the manager re-checks version and digest | — |
| P2: `maintain` as system actor | Holds (no escalation) | `:1007-1098`; `promote_soaked` re-runs `install_package` in full (`manager.rs:2780-2826`) | It compiles under the lock (V5) |
| P2: release-age soak | **Wrong** | `manager.rs:201-213`; `cli/plugin.rs:226-235,327` | V1 |
| P2: test overrides leak | Holds | `app.rs:288-294` is `cfg(feature="testing")`; the production default is 24 h (`kernel/plugins.rs:1749`) | — |
| P3: request paths enqueue jobs | Holds (none do) | only kernel unit jobs (`jobs.rs:465-575`) | — |
| P3: page cache serves only anonymous, URL-keyed props | Holds | `pages.rs:340-391`; `site.rs:66-70,114-118` | — |
| P3: "no cache while a module hooks read hooks" | Incomplete | `pages.rs:210-219` | V7 | The page-cache bypass rule is incomplete | Low | fix written — exploit test `v7_a_bundle_scoped_read_hook_on_any_type_bypasses_the_page_cache`, failed first, mutation-checked; awaiting independent verification | `v7_a_bundle_scoped_read_hook_on_any_type_bypasses_the_page_cache` |
| P3: headers | Holds | `private`, `Vary: cookie` (`pages.rs:431-443`) | Info: `private, max-age` lets a shared browser show signed-in site pages after logout |
| P3: admin jobs and caches pages | Hold (authority, CSRF via the shared admin layer) | `admin/jobs.rs:98-115` | The audit record is written after the operation, in a separate transaction (V11) |

## New findings

### High

**V1. A backdated release skips the soak period.**
- **Where:** `corlith-plugin/src/manager.rs:201-215`. The soak runs from `package.published_at()`, which is publisher-signed. `corlith-cli/src/plugin.rs:226-235,327` exposes `--published-at`.
- **Attack:** whoever holds the publisher key, or the scheduled AI publishing agent once compromised, signs v1.1 with `published_at = now − 30 days`. It contains new exfiltration code within the plugin's existing grants. `wait()` returns `None`, so it auto-activates on every site at once.
- **Why the checks miss it:** the docs (`:143-146`) admit the timestamp is only the publisher's claim, yet it is the only input. `SoakFromArrival` applies to undated releases only.
- **Confidence:** confirmed by reading.
- **Fix:** soak from `max(published_at, first_seen_at)`. Record `first_seen_at` in the ledger when the site first stages the release. Accept an earlier start only from a registry attestation.
- **Exploit test:** with minimum 24 h, install an upgrade signed with `published_at` 30 days ago. It must stage with `soak_until ≥ arrival + 24h`, and `maintain(now+1h)` must not promote it.

### Medium

**V2. Renaming a bundle silently lifts a plugin's bundle-scoped restrictions.**
- **Where:** `bundle_rename.rs:43-96` moves role grants only. Plugin hooks bind to the literal name (`hook_policy.rs:882`; `access.rs:75` dispatches `entity.content.<new>.access`).
- **Attack:** a limited actor with `structure.administer` renames `secret` to `secret2`. Tenancy plugin hooks `entity.content.secret.{access,restrict_query}` never fire again. The held-plugin stubs carry the old name too. The only audit record is `bundle.rename`, with no confirmation and no step-up.
- **Why the checks miss it:** the restriction diff compares plugin versions, not plugin hooks against site structure.
- **Confidence:** confirmed by reading.
- **Fix:** refuse a rename while any plugin, enabled or held, subscribes to `entity.<type>.<old>.*`, or require the itemised removal confirmation with full authority.
- **Exploit test:** a limited structure administrator renames the bundle. Expect a conflict, and an anonymous request for the node still gets 404.

**V3. Removing restrictions (disable/uninstall) needs no step-up and is open to limited actors.**
- **Where:** `governance/plugins.rs:477-575`. No `step_up`, and `plugin_authority` accepts `Limited` holding `plugin.administer`. Enable and approve, which *add* authority, do require the password (`:359,405`).
- **Attack:** a hijacked session of a delegated plugin administrator submits the displayed confirmation and disables the tenancy plugin. Content the actor could not grant (`view_unpublished`, other tenants) becomes visible to users. That breaks the F2 rule "confer only what you hold", this time through removal.
- **Confidence:** confirmed by reading.
- **Fix:** for a plugin whose removal list is non-empty, require full authority plus step-up. Apply the same to `save_settings` of a security-critical plugin.
- **Exploit test:** a user with only `plugin.administer` disables a security-critical plugin with a correct confirmation. Expect 403. An administrator without a password gets 422.

**V4. Ledger pin and exemption injection by appending (F6 variant).**
- **Where:**
  - `harden.rs:14-15`: the runtime role keeps INSERT on `plugin_ledger`.
  - `state.rs:596-651`: the chain is unkeyed and the anchor checks only a prefix.
  - `state.rs:745-811`: replay trusts every entry.
- **Attack:** with the application's DB credentials (F6's threat model), append a correctly chained `Pin{reason:"approved", key: attacker}`, or an `Exemption` for chosen contents signed by a revoked key. At the next boot the attacker's key is pinned, so their upgrades need no publisher-change review, or the revoked contents run.
- **Why the checks miss it:** the F6 test covers only the state row.
- **Confidence:** confirmed by reading.
- **Fix:** add an HMAC to each entry with a key kept in the settings file. Alternatively, require the ledger to equal the exported head at boot, bounding the extra entries with a journal.
- **Exploit test:** insert a chained Pin row as the runtime role and reboot. A package from that key must stage as a publisher change.

**V5. Every entity write now serialises behind the authority gate.**
- **Where:**
  - `governance/mod.rs:750-762`: `lock()` updates `governance_lock` and holds that row until commit.
  - `app.rs:684-688`: every entity commit updates the same row.
  - The gate holds the row during wasm compilation (`governance/plugins.rs:288-298` → `manager.rs:1550`; also `maintain`/`promote_soaked`), during argon2 hashing (`mod.rs:1788-1793` → `account.rs:311`), and for unauthenticated reset and verify POSTs even with bogus tokens.
  - Gate operations that write `entities` (bundle rename, field removal) take the locks in the opposite order to entity transactions.
- **Impact:**
  - All content writes on every instance stall, and can time out, during each plugin install or soak promotion.
  - The process mutex makes reset and verify floods queue.
  - Deadlock aborts are likely when a bundle rename runs concurrently with saves.
- **Confidence:** contention confirmed by reading; deadlock likely.
- **Fix:** move the epoch to its own counter row (or a sequence) incremented by both, never by the gate's lock row. Compile before taking the lock. Validate tokens and hash before locking.
- **Test:** hold `governance.lock()` in one task; an entity save in another must complete within 100 ms.

**V6. Global mail admission ceiling allows a site-wide reset lockout (latent).**
- **Where:** `mail/admission.rs:59-80`: 20 per client and 2000 globally, per class, per hour.
- **Attack:** 100 IPv6 /64s, a fraction of a single /48, exhaust the Reset class. Nobody can reset a password for an hour. Behind a proxy without trusted forwarding, every client shares one key, so the whole site gets 20 resets an hour.
- **Confidence:** likely (I did not re-read the enqueue path).
- **Fix:** aggregate clients by /48 and ASN-sized prefixes. Make the global ceiling defer instead of refuse, or reserve a per-recipient admission that the ceiling cannot starve.
- **Test:** 200 distinct /64s from one /48 send 20 resets each; a reset from an unrelated IP must still be admitted.

### Low

**V7. The page-cache bypass rule is incomplete.** `pages.rs:210-219` checks only type-level `content` hooks. Bundle-scoped `entity.content.<bundle>.*` hooks and other entity types (`/content/{id}` loads any type, `site.rs:122-125`) hooked by a native module, for example a future media module, do not disable caching.
- **Fix:** match `entity.*.{access,load,restrict_query}` from any non-kernel provider.

**V8. Cache churn and flooding.** The epoch is in every key (`pages.rs:390-391`), so any entity write orphans every page, and `?offset=<any u64>` (`support.rs:58-63`) multiplies entries. The DB tier refuses new entries once the bin is full (`database.rs:463-476`) until the hourly prune runs, so caching is silently off. This is denial of the cache, not a leak.
- **Fix:** clamp the offset to the page count; let the DB tier evict entries of superseded epochs.

**V9. Recovery preconditions are UI-only.** `manager.rs:2645-2774` does not require the plugin to be held or its signer revoked; only the display list does (`kernel/plugins.rs:785`). An administrator can activate any retained version with its old grant, bypassing staging reasons. The display's `removes` and the decision's are computed from different data.

**V10. Stale `record.restrictions` while Disabled.** After an upgrade or activation of a Disabled plugin (`manager.rs:1723,3089`), the review, `versions()` and the acknowledgement show the previous version's restrictions. The enable acknowledgement is then vacuous.

**V11. Jobs confinement and job-action audit.** `JobSystem::producer(name)` (`kernel/jobs.rs:304-310`) gives any holder of the app context any module's producer, including `kernel`. Separately, job and cache admin actions run before their audit record, in a separate transaction (`governance/mod.rs:240-243`).

**Informational.** Plugin KV changes do not move the decision epoch. The audit chain has no external anchor.

## Part 4 — Verdict for the owner

**(a) Fourth-review findings.**
- **Closed:** F5, F7, F10c, F10d, F10f, F10g. F1 is closed for manifest-visible changes.
- **Incomplete:**
  - F1 as an invariant (V2);
  - F2 (V3);
  - F4 (V6);
  - F6 (V4);
  - F9 against DB credentials;
  - F10e between modules.
- **Newly broken:** the soak period's protection against stolen keys (V1), and write availability (V5, a regression introduced by the F5 fix).
- **Not verified:** F3 is holding on my reading only. F8, F10a, F10b and F10h were not re-verified.

**(b) Sonnet-written layers.**
- **Adoption layer:** mostly sound, and the gate placement is correct. Rework needed: release age (V1), removal authority (V3), recovery preconditions (V9), stale data (V10).
- **Jobs and cache wiring:** confidentiality is sound. Rework the epoch storage (V5), the bypass rule (V7) and cache bounding (V8).

**(c) Needs a human security engineer or an owner decision before public release:**
1. An automatic-upgrade trust model independent of publisher-supplied time: registry-attested times or a transparency log (V1).
2. Whether removing a plugin's restrictions, and structure changes that do so, are authority changes reserved to full administrators (V2, V3).
3. A ledger and audit anchor key held outside the database (V4).
4. An explicit statement that handler semantics, plugin settings and KV-driven policy are outside the restriction invariant.
5. Client-identity derivation behind proxies, and the shape of global admission limits (V6).

**(d) Wire mail and media next?**
- **Mail: No.** V6 lets an outsider lock every user out of password resets. Proxy-aware client keys must also be settled first.
- **Media: No for now.** I did not re-verify F10a or F10b. V7 must be fixed before media registers entity hooks, or its pages will be cached past its access logic.

## Not covered

- The F8 tripwire, the F3 build report (allowed proc-macros, dep-info, env reads) and diagnostics sanitisation.
- The F10a, F10b and F10h internals, and the mail enqueue transaction.
- Worker shutdown and schedules beyond the kernel's.
- Frontend code, and SSR.
- Whether the reset and verify POSTs have a per-IP throttle.
- Wasmtime resource accounting.
- Nothing was built or run.

## Design decisions for the project owner

1. **How automatic upgrades are trusted.** The soak period must not depend on the publication time the publisher signs. Choose between registry-attested release times and a transparency log, or measure the soak from when the site first saw the release (V1).
2. **Whether removing restrictions is an authority change.** Decide whether disabling or uninstalling a security-critical plugin, and structure changes that disable its hooks (bundle rename), are reserved to full administrators with step-up (V2, V3).
3. **Trust anchors outside the database.** Decide on a key kept outside the database (in the settings) that authenticates ledger entries and anchors the audit chain head, so the runtime role's INSERT cannot forge either (V4).
4. **The scope of the restriction invariant.** State explicitly that handler semantics, plugin settings and KV-driven policy are outside the "restrictions never shrink without review" invariant, or extend review to them.
5. **Client identity and admission limits.** Decide how client identity is derived behind proxies, and how global admission limits are shaped, so that many clients cannot exhaust a class such as password resets (V6).

## Status

Statuses below were set by the independent sixth-pass review of `d125bf6` (`2026-12-13-sixth-review.md`).

| ID | Title | Severity | Status | Proving exploit test |
|---|---|---|---|---|
| V1 | A backdated release skips the soak period | High | incomplete — see sixth review W4, W5 | `v1_a_backdated_release_still_soaks_from_first_sight` |
| V2 | Renaming a bundle silently lifts a plugin's bundle-scoped restrictions | Medium | verified closed by sixth review (for rename, delete and import of enabled and held subscribers; remaining scope gaps: sixth review W7) | `v2_a_bundle_a_plugin_restricts_cannot_be_renamed_or_deleted`, `v2_bundle_subscribers_lists_enabled_and_held_plugins` (plugin side) |
| V3 | Removing restrictions (disable/uninstall) needs no step-up and is open to limited actors | Medium | incomplete — see sixth review W1 | `v3_a_limited_actor_cannot_remove_a_security_critical_plugins_restrictions`, `v3_an_administrator_needs_the_password_to_remove_a_security_critical_plugin` |
| V4 | Ledger pin and exemption injection by appending (F6 variant) | Medium | incomplete — see sixth review W2, W3, W10 | `v4_an_appended_pin_is_not_trusted_when_the_ledger_is_keyed` |
| V5 | Every entity write now serialises behind the authority gate | Medium | verified closed by sixth review | `v5_an_entity_save_does_not_wait_for_the_authority_gate`, `v5_a_bogus_token_never_takes_the_gate`, `v5_passwords_are_hashed_before_the_gate_is_taken`, `v5_a_plugin_is_compiled_before_the_gate_is_taken`, `v5_a_bundle_rename_beside_entity_saves_never_deadlocks`, `a_commit_marker_is_left_to_the_enclosing_transaction` |
| V6 | Global mail admission ceiling allows a site-wide reset lockout (latent) | Medium | incomplete — see sixth review W6 | `v6_one_network_cannot_lock_everyone_out_of_password_resets`, `v6_a_reached_ceiling_still_admits_each_recipients_first_request` |
| V7 | The page-cache bypass rule is incomplete | Low | verified closed by sixth review (informational note: sixth review W8) | `v7_a_bundle_scoped_read_hook_on_any_type_bypasses_the_page_cache` |
| V8 | Cache churn and flooding | Low | verified closed by sixth review | `v8_an_out_of_range_offset_never_becomes_a_cache_key`, `v8_the_variants_of_one_path_are_bounded`, `v8_superseded_entries_are_evicted_without_the_hourly_prune` |
| V9 | Recovery preconditions are UI-only | Low | verified closed by sixth review | `v9_recovery_requires_a_held_plugin_whose_signer_is_refused`, `v9_the_recovery_listing_is_the_decision` |
| V10 | Stale `record.restrictions` while Disabled | Low | verified closed by sixth review | `v10_upgrade_while_disabled_then_enable_shows_the_new_restrictions` |
| V11 | Jobs confinement and job-action audit | Low | verified closed by sixth review (informational note: sixth review W8) | `v11_a_job_action_is_audited_before_it_runs`, `v11_the_shared_context_offers_no_producer_lookup_by_name` |
