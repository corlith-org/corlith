# Sixth-pass security review — 2026-12-13

**Scope.** Commit `d125bf6` (fixes for the fifth review's findings V1–V11), on branch `foundation`.

**Nature of the review.** This was a read-only code review. Nothing was built, compiled, tested or run, and no code was changed. Comments, documentation, test names and earlier status tables were treated as unverified claims.

---

## Executive summary

- **The V5 concurrency rework (Sonnet) holds.** Every authority decision is re-read under the gate's lock. `Governance::lock` is the only place that creates a `Scope` (`governance/mod.rs:871`), and every gate release moves the epoch (`:734-737`). So the rule "a nested entity transaction leaves the bump to the gate" is sound.
- **V3 is incomplete.** Removing restrictions through **enable** or **approve** is still open to a limited actor (W1).
- **V4 is incomplete.** An attacker can replay correctly MACed entries (W2). Adopting a key trusts every row appended since the last exported head (W3).
- **V1's core holds.** A backdated `published_at` no longer helps. A soak can still be pre-seeded (W4), and the state row's `soak_until` is trusted (W5).
- **V6 is incomplete behind an unconfigured reverse proxy** (W6).
- **V2, V7, V8, V9, V10 and V11 hold within their stated scope.**
- **The V4 exploit test is intact.**

## Verdicts

| Finding | Verdict | Evidence | What remains exploitable |
|---|---|---|---|
| V1 | Incomplete | `manager.rs:199-227` (`from = max(min(published, now), floor)`); `first_sight` at `:1816-1824`; attestation bound to id, version and contents digest (`package.rs:212-243`) | W4, W5. Backdating, a future date and moving an attestation to other contents all fail. The undated default is `SoakFromArrival`. |
| V4 | Incomplete | MAC over the entry including `prev` (`state.rs:681-687`); forks allowed, duplicates not checked (`:777-832`); last pin wins (`:232`, `:1053-1069`) | W2, W3. With no key in production the V4 attack stays fully open (W10). |
| V5 | Holds | Tokens re-redeemed and status re-checked under the lock (`account.rs`, the `*_with` functions); password policy re-checked on the plaintext; compile cache keyed by the wasm digest (`runtime/mod.rs:437`); entity commit marker skipped only when nested (`entity/storage.rs:433`) | None found. Every gate commit, including anonymous reset and verify, moves the epoch and so cools the page cache. That is acceptable. |
| V3 | Incomplete | Disable, uninstall and settings are covered (`governance/plugins.rs:491-530`); enable and approve are not (`:357-371`, `:402-422`) | W1 |
| V2 | Holds (scoped) | Rename, delete and import are refused (`bundle_rename.rs:72`, `access.rs:609`, `governance/mod.rs:2030-2043`); held plugins included (`manager.rs:3086-3136`); an entity's bundle cannot change (`EntityData` has no bundle) | W7 |
| V7 | Holds | `pages.rs:216-223`, evaluated per request; any installed plugin disables caching | W8 (Info) |
| V8 | Holds | Offset clamped before it becomes a key (`admin/site.rs:59-84`); variant cap (`pages.rs:475-494`); clearing the whole bin only makes the cache cold, never stale (the epoch is in every key) | A tracked-path slot can be claimed by any request with a query: anyone can keep query pages uncached. Acceptable. |
| V6 | Incomplete | `delivery.rs` `try_admit`: the fallback runs only when the *global* bucket is full | W6 |
| V9 | Holds | `manager.rs:2811-2840`, used by both the listing and the decision | — |
| V10 | Holds | `manager.rs:1856`, `:1875`, `:3386-3408` | — |
| V11 | Holds | `jobs.rs` `minted` is private; `hand_out` runs at assembly; attempted, completed and failed records written (`governance/mod.rs:330-380`) | W8 (Info) |
| Process point | Intact | `review5.rs:290-311` still asserts the plugin is held, listings are denied, and the forged key stages as a publisher change. The late-moved assertion is the harmless `ledger_authenticated()` at `:302`. No weakened assertion found. | — |

## New findings

### W1 (Medium). A limited actor can still remove restrictions by enable or approve.
- **Where:** `governance/plugins.rs:357-371` (enable) and `:402-422` (approve). They use `step_up` plus `plugin_authority`, which accepts `Limited`; `check_grant` covers capabilities only.
- **Attack:** a delegated administrator holding `plugin.administer`, with their own password (or a hijacked session plus a phished password), acts on a tenancy-plugin release that drops `entity.content.access`. There are two routes:
  - If the plugin is enabled, the release stages as a weakening, and they approve it with the acknowledgement.
  - If it is disabled, the upgrade does not stage at all (the V10 test asserts this at `review5.rs:397`), and they enable it.
- **Gain:** the restriction is lifted with less than full authority. That is exactly what V3 forbids.
- **Confidence:** confirmed by reading.
- **Fix:** when `removed` or the acknowledged list is non-empty, require `Authority::Full` under the lock, in both functions.
- **Test:** `w1_a_limited_actor_cannot_approve_or_enable_a_version_that_removes_restrictions`. Expect 403 on both paths; an administrator still succeeds.

### W2 (Medium-Low). Replaying an authentic ledger entry re-pins an old publisher key.
- **Where:** `state.rs:777-832` and `:838-869`.
- **Attack:** with only the runtime role's INSERT, copy the row of an old `Pin{K_old}` that a rotation to `K_new` superseded. It passes all checks:
  - Its `prev` is earlier in the ledger, which is a legal fork.
  - Its MAC is genuine.
  - On replay it becomes the last pin.
- **Gain:** packages signed with `K_old` become routine auto-upgrades, not publisher changes. This needs `K_old` to still be trusted for the id and not revoked.
- **Why the checks miss it:** only forged entries are tested.
- **Confidence:** confirmed by reading; the gain depends on `trusted_keys`.
- **Fix:** reject a duplicate `entry_hash` (or a duplicate MAC) in `verify_ledger`. Since the MAC covers every field, an exact copy is the only replay possible. Alternatively, MAC the `seq`.
- **Test:** pin K1, rotate to K2, append a byte-identical copy of the K1 pin row, restart. Expect tampering to be reported and a K1 package to stage as a publisher change.

### W3 (Medium-Low). Adoption trusts whatever was appended since the last anchor, and can be blocked by a fake checkpoint.
- **Where:** `state.rs:892-931`; `governance/plugins.rs:1234-1266`.
- **Attack:** before the operator sets the key, an attacker with DB credentials appends a chained `Pin` or `Exemption`. At the next startup, adoption is automatic and its audit record names only counts. `verify_ledger` checks only that the ledger *begins* with the anchored head, so every row appended since the last export is vouched for and from then on trusted.
- **Second issue:** `already_keyed` accepts any `Adopted` row without checking its MAC. Inserting a fake one prevents adoption for good, leaving every plugin held (a denial of service that needs DB credentials).
- **Confidence:** confirmed by reading.
- **Fix:**
  - Adopt only when `entries.len() == anchor.entries`, or list the surplus entries and require an explicit CLI confirmation.
  - Check the MAC of `Adopted` in `already_keyed`.
- **Test:** export the head, append a forged pin, set the key, restart. Adoption must be refused, or must exclude the surplus row.

### W4 (Low-Medium). A soak can be pre-seeded.
- **Where:** `manager.rs:1816-1824`. The first sighting is persisted before the staging reasons are computed, before the gate's `Refuse` (`:1925`) and before the `replacement()?` error (`:1892`). Staged candidates do not count as installed versions (`state.rs:378`).
- **Attack:** with a stolen publisher key:
  1. Publish malicious v2.0 requesting capability X. Sites stage it for review and record first sight at T0. Administrators reject it.
  2. Weeks later, publish a benign v1.5 requesting X. Administrators approve it.
  3. Auto-upgrade offers v2.0 again. It has no reasons, the soak runs from T0, and it activates everywhere at once without ever having run anywhere.
- **Confidence:** likely.
- **Fix:** record first sight only where `wait()` is consulted (no reasons remain), or clear it when a candidate is rejected or refused.
- **Test:** the scenario above; v2.0 must stage with `soak_until ≥ now + minimum`.

### W5 (Low). Promotion of a soaked candidate trusts the state row.
- **Where:** `promote_soaked` selects candidates by the state row's `soak_until` (`manager.rs:3051`), and `install_package(.., soaked=true)` skips `wait` entirely (`:1936`). The state row is not authenticated.
- **Attack:** DB credentials plus the publisher key: set `soak_until = 1`, and the next maintenance run activates the candidate.
- **Confidence:** confirmed by reading.
- **Fix:** drop the `!soaked` short-circuit. `wait(&package, first_seen)` from the keyed ledger already returns `None` once the release is old enough.
- **Test:** edit the staged candidate's `soak_until`, run `maintain`, and expect it to stay staged.

### W6 (Medium, V6). Behind an unconfigured proxy, one client locks everyone out of resets.
- **Where:** `delivery.rs` `try_admit` (fallback only when the global bucket is the blocked one); `client.rs:22-27`, which gives no warning.
- **Attack:** with no `trusted_proxies`, every visitor is the proxy's key. 20 reset requests an hour block all resets site-wide, and the per-recipient fallback never triggers. This is the common deployment.
- **Second issue:** past the ceiling, admissions are bounded only by 200 per network per hour, times however many /48s the attacker holds (a hosted /32 is 65,536 of them). Queue growth is unbounded again; before the fix it was capped at 2000 an hour.
- **What holds:** no enumeration lever was found, since the recipient bucket is keyed on the address as asked. The per-recipient fallback delivers a working link to the victim, so it does not lock them out.
- **Fix:**
  - Warn, or refuse to start in production, when requests arrive from private peers carrying `X-Forwarded-For` and no trusted proxy is set.
  - Admit the per-recipient allowance against its own bounded reserve bucket, independent of the client and network buckets.
- **Test:** all requests from one peer, 20 resets for random addresses; a reset for a real user must still be admitted. Also: past the ceiling, 10k /48s must not enqueue more than the reserve.

### W7 (Low, V2 scope). Structure changes the bundle refusal does not cover.
These are not covered:
- type-level `entity.content.access` handlers that branch on the bundle name in the payload (a rename lifts them; likely);
- disabled plugins with bundle hooks: after a rename, enabling one acknowledges restrictions that bind to nothing;
- deleting a field a handler depends on.

The first is the same lift as V2. **Fix:** refuse renames while any enabled or held plugin has a type-level restriction hook for that entity type.

### W8 (Info). Module names `kernel` and `cache` are not reserved.
Module names are not reserved (`module.rs:172-183`). A native module named `kernel` or `cache` would be trusted by the page-cache rule (`pages.rs:210`) and handed the kernel's job producer (`app.rs:819`). Reserve both names.

### W9 (Info). Precompiling bypasses the compile budget for a non-pinned trusted key.
`precompile_trusted` (`kernel/plugins.rs:753-772`) compiles packages from a trusted key that is not the pinned one without charging the compile budget. Only an administrator can reach it.

### W10 (Medium). Without a ledger key, production only logs an error.
- Key handling is clean: `LedgerKey`'s `Debug` is redacted; error messages do not echo the key; it is kept as `SecretText`.
- **Without a key, production only logs an error** (`app.rs:746-752`). Against the stated bar (a motivated attacker, automatic upgrades) that is not acceptable: the V4 attack stays fully open.
- **Fix:** refuse to start in production while plugins are installed, unless an explicit `plugins.allow_unauthenticated_ledger` is set.

## Answers for the owner

- **(a) The V5 rework is sound enough to build on.** No redo is needed. Add a guard test that `Scope::begin` has exactly one caller, the gate, because the nested-marker skip depends on it.
- **(b) Wire `corlith-mail` with sign-up, verify and reset pages: no, not yet.** Fix W6 first (proxy detection and a bounded recipient reserve). Both are small.
- **(c) Wire `corlith-media` uploads: no, not yet.** V7 now covers media's entity hooks on the cache side. Before saying yes I would need:
  - F10a and F10b re-verified: upload sniffing, SVG handling, serving headers and storage-path confinement;
  - a test showing a page touching media is not cached once the media module registers its access hooks;
  - confirmation that media's provider name is not `kernel` or `cache` (W8).

## Not covered

- The kernel, admin, mail and entity `v*_` tests, and the CLI `v4_` test bodies.
- The `stage()` and `reject()` internals.
- The registry polling and auto-upgrade fetch path, which matters for W4.
- The deadlock argument for MySQL gap locks.
- The kernel-side V4 adoption test.
- The admin handlers' password pass-through.

## Status

| ID | Title | Severity | Status | Proving exploit test |
|---|---|---|---|---|
| W1 | A limited actor can still remove restrictions by enable or approve | Medium | fix written — exploit test `w1_a_limited_actor_cannot_approve_or_enable_a_version_that_removes_restrictions`, failed first, mutation-checked; awaiting independent verification | `crates/corlith-admin/tests/sixth_review.rs` |
| W2 | Replaying an authentic ledger entry re-pins an old publisher key | Medium-Low | fix written — exploit test `w2_a_replayed_authentic_pin_does_not_re_pin_an_old_key`, failed first, mutation-checked; awaiting independent verification | `crates/corlith-plugin/tests/review6.rs` |
| W3 | Adoption trusts whatever was appended since the last anchor, and can be blocked by a fake checkpoint | Medium-Low | fix written — exploit tests `w3_adoption_refuses_entries_appended_after_the_anchored_head` and `w3_a_forged_adoption_checkpoint_does_not_block_adoption`, failed first, mutation-checked; awaiting independent verification ; kernel side: exploit test `w3_surplus_ledger_entries_are_not_adopted_automatically` and CLI test `w3_ledger_adopt_lists_the_surplus_and_adopts_only_with_a_decision`, failed first, mutation-checked | `crates/corlith-plugin/tests/review6.rs` |
| W4 | A soak can be pre-seeded | Low-Medium | fix written — exploit tests `w4_a_rejected_release_does_not_keep_its_soak_clock` and `w4_a_superseded_or_refused_release_restarts_its_soak`, failed first, mutation-checked; awaiting independent verification | `crates/corlith-plugin/tests/review6.rs` |
| W5 | Promotion of a soaked candidate trusts the state row | Low | fix written — exploit test `w5_promotion_ignores_an_edited_soak_until`, failed first, mutation-checked; awaiting independent verification | `crates/corlith-plugin/tests/review6.rs` |
| W6 | Behind an unconfigured proxy, one client locks everyone out of resets | Medium | fix written — exploit tests `w6_one_shared_client_key_cannot_lock_a_real_user_out_of_resets`, `w6_past_the_ceiling_admissions_are_bounded_by_the_reserve` (mail), `w6_production_on_an_internal_bind_needs_a_proxy_decision` (core), `w6_an_unconfigured_proxy_is_a_visible_warning` (kernel), `w6_the_dashboard_shows_the_unconfigured_proxy_warning` (admin), failed first, mutation-checked; awaiting independent verification | `crates/corlith-mail/tests/sixth_review.rs` |
| W7 | Structure changes the bundle refusal does not cover | Low | fix written — plugin side as above; kernel side: exploit tests `w7_a_type_level_restriction_hook_blocks_bundle_changes` and `w7_disabled_plugins_bound_to_a_bundle_are_a_warning`, failed first, mutation-checked; awaiting independent verification (deleting a field a handler depends on is not covered) | `crates/corlith-admin/tests/sixth_review.rs` |
| W8 | Module names `kernel` and `cache` are not reserved | Info | fix written — exploit test `w8_a_module_named_like_a_kernel_provider_is_a_build_error`, failed first, mutation-checked; awaiting independent verification | `crates/corlith-kernel/tests/sixth_review.rs` |
| W9 | Precompiling bypasses the compile budget for a non-pinned trusted key | Info | open | |
| W10 | No ledger key in production only logs an error | Medium | fix written — exploit tests `w10_production_without_a_ledger_key_refuses_to_start_with_a_plugin_installed`, `w10_the_explicit_unsafe_setting_starts_with_a_warning_and_an_audit_record`, `w10_without_plugins_production_starts_and_the_first_install_is_refused`, failed first, mutation-checked; awaiting independent verification | `crates/corlith-kernel/tests/sixth_review.rs` |
