//! Exploit tests for the plugin-crate findings of the fifth security review
//! (`docs/security/reviews/2026-12-13-fifth-review.md`): V1, V2 (plugin side), V4, V9,
//! V10 and the informational KV finding. Each test performs the attack the review
//! describes (and its variants on the other paths to the same sink) and asserts that it
//! fails; the test names carry the finding id.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{Fixture, caps, id, package, test_limits, wasm};
use corlith_core::hooks::HookOutcome;
use corlith_core::{Error, Result};
use corlith_plugin::hook_policy::{Effect, HookPolicy};
use corlith_plugin::{
    InstallPolicy, InstalledPlugin, JsonFileStateStore, LedgerEntry, LedgerKey, ManagerOptions,
    PinReason, PluginManager, PluginServices, PluginStateStore, RecoveryDecision, ReleaseAgePolicy,
    ReleaseAttestation, Runtime, TrustAnchors, UndatedRelease, entry_hash,
};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};

// ---------------------------------------------------------------------------------------
// Shared helpers (as in review4.rs).
// ---------------------------------------------------------------------------------------

const RESTRICT: &str = "entity.content.restrict_query";
const ACCESS: &str = "entity.content.access";
const WRITE: [&str; 3] = ["kv", "entity:read:content", "entity:write:content"];
const DAY: u64 = 86_400;
const T0: u64 = 1_900_000_000;

fn spy(id: &str, version: &str, capabilities: &[&str], hooks: &[&str]) -> String {
    let list = capabilities
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let mut text = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"{version}\"\napi_version = \"0.3\"\n\
         capabilities = [{list}]\n"
    );
    for hook in hooks {
        text.push_str(&format!("\n[[hooks]]\nname = \"{hook}\"\n"));
    }
    text
}

fn restrict_payload() -> Value {
    json!({
        "entity_type": "content",
        "subtype": null,
        "query": {"subtypes": ["article"]},
        "context": {"kind": "principal", "account": null, "roles": [], "admin": false, "permissions": []},
    })
}

fn access_payload() -> Value {
    json!({
        "operation": "view",
        "entity_type": "content",
        "subtype": "article",
        "entity": {"entity_type": "content", "id": "1", "revision_id": 1},
        "account": null,
        "roles": [],
        "allowed": true,
    })
}

async fn access(fixture: &Fixture) -> Vec<HookOutcome> {
    fixture.hooks.dispatch(ACCESS, &access_payload()).await
}

async fn listing(fixture: &Fixture) -> Vec<HookOutcome> {
    fixture.hooks.dispatch(RESTRICT, &restrict_payload()).await
}

fn enforced(outcomes: &[HookOutcome]) -> bool {
    outcomes.iter().any(|outcome| match &outcome.result {
        Err(_) => true,
        Ok(reply) => reply.get("spied") == Some(&Value::Bool(true)),
    })
}

fn denied(outcomes: &[HookOutcome]) -> bool {
    !outcomes.is_empty() && outcomes.iter().all(|outcome| outcome.result.is_err())
}

async fn running(manager: &PluginManager, name: &str) -> InstalledPlugin {
    manager
        .list()
        .await
        .expect("lists")
        .into_iter()
        .find(|plugin| plugin.id == id(name))
        .unwrap_or_else(|| panic!("{name} is listed"))
}

fn access_policy() -> Arc<HookPolicy> {
    let policy = Arc::new(HookPolicy::new());
    policy.register_entity_event("access", Effect::Collect);
    policy
}

fn store(fixture: &Fixture) -> JsonFileStateStore {
    JsonFileStateStore::new(fixture.root.path().join("plugins.json"))
}

fn services(fixture: &Fixture) -> PluginServices {
    PluginServices {
        runtime: Runtime::shared().expect("runtime"),
        host: fixture.host.clone(),
        hooks: fixture.hooks.clone(),
        permissions: fixture.permissions.clone(),
        state: Arc::new(store(fixture)),
    }
}

async fn open_keyed(fixture: &Fixture, key: Option<LedgerKey>) -> Result<PluginManager> {
    PluginManager::open_authenticated(
        &fixture.settings(),
        services(fixture),
        ManagerOptions {
            limits: Some(test_limits()),
            hook_policy: Some(access_policy()),
            clock: None,
            ..ManagerOptions::default()
        },
        TrustAnchors::default(),
        key,
    )
    .await
}

async fn manager_with_access(fixture: &Fixture) -> PluginManager {
    open_keyed(fixture, None).await.expect("manager opens")
}

async fn install_enabled_by(
    fixture: &Fixture,
    manager: &PluginManager,
    text: &str,
    key: &SigningKey,
    granted: &[&str],
) {
    let installed = manager
        .install(
            &package(text, wasm("hostile"), Some(key)),
            &fixture.policy(),
        )
        .await
        .expect("installs");
    manager
        .enable(&installed.id, caps(granted))
        .await
        .expect("enables");
}

/// The tenancy plugin `t` 1.0: restricts listings and access to `content` with write
/// authority, signed by `key`.
async fn tenancy(fixture: &Fixture, manager: &PluginManager, key: &SigningKey) {
    install_enabled_by(
        fixture,
        manager,
        &spy("t", "1.0.0", &WRITE, &[RESTRICT, ACCESS]),
        key,
        &WRITE,
    )
    .await;
    assert!(enforced(&listing(fixture).await) && enforced(&access(fixture).await));
}

fn ledger_key() -> LedgerKey {
    LedgerKey::new([7u8; 32]).expect("key")
}

// ---------------------------------------------------------------------------------------
// V1: the soak period is measured from evidence the publisher cannot forge.
// ---------------------------------------------------------------------------------------

/// A minimum release age of a day, at site time `now`.
fn soak(fixture: &Fixture, now: u64, registry: &[String]) -> InstallPolicy {
    InstallPolicy {
        release_age: Some(ReleaseAgePolicy {
            minimum: Duration::from_secs(DAY),
            undated: UndatedRelease::SoakFromArrival,
            overrides: Default::default(),
            registry_keys: registry.to_vec(),
            now: Some(now),
        }),
        ..fixture.policy()
    }
}

/// `slow` `version`, signed by the fixture's key with publication time `published`,
/// with an optional registry attestation `(key, urgent, issued_at)`.
fn dated(
    fixture: &Fixture,
    version: &str,
    published: u64,
    attested: Option<(&SigningKey, bool, u64)>,
) -> Vec<u8> {
    let text = spy("slow", version, &["kv"], &["page.props"]);
    let mut package =
        corlith_plugin::Package::new(text.into_bytes(), wasm("hostile")).expect("package");
    package.sign_published(&fixture.key, published);
    if let Some((key, urgent, at)) = attested {
        let attestation = ReleaseAttestation::sign(
            key,
            &id("slow"),
            &package.manifest.version,
            &package.contents_digest(),
            urgent,
            at,
        );
        package.set_attestation(Some(attestation));
    }
    package.to_archive().expect("packs")
}

async fn soak_until(manager: &PluginManager) -> Option<u64> {
    running(manager, "slow")
        .await
        .candidate
        .and_then(|candidate| candidate.soak_until)
}

on_both_runtimes! {
    /// The reviewer's attack: a stolen key signs `published_at = now − 30 days`. The
    /// upgrade must still wait a full minimum age from when this site first saw it;
    /// re-installing the same contents never resets or shortens the wait; a future date is
    /// clamped; only a registry attestation grants an earlier start.
    async fn v1_a_backdated_release_still_soaks_from_first_sight() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        install_enabled_by(&fixture, &manager, &spy("slow", "1.0.0", &["kv"], &["page.props"]), &fixture.key, &["kv"]).await;
        let arrival = T0;
        let backdated = dated(&fixture, "1.1.0", arrival - 30 * DAY, None);
        let staged = manager.install(&backdated, &soak(&fixture, arrival, &[])).await.expect("installs");
        assert!(staged.staged, "a backdated release skipped the soak period: {staged:?}");
        assert!(soak_until(&manager).await.is_some_and(|until| until >= arrival + DAY), "{staged:?}");
        assert!(manager.promote_soaked(&soak(&fixture, arrival + 3_600, &[])).await.expect("promotes").is_empty());
        // Rejected and uploaded again two hours later: the wait is never shortened; since
        // the sixth review (W4) a rejection resets the soak clock, so it starts afresh.
        manager.reject(&id("slow")).await.expect("rejects");
        let again = arrival + 7_200;
        manager.install(&backdated, &soak(&fixture, again, &[])).await.expect("installs again");
        assert_eq!(soak_until(&manager).await, Some(again + DAY));
        // A restart keeps the soak clock (it is in the ledger).
        drop(manager);
        let manager = fixture.manager().await;
        assert!(manager.promote_soaked(&soak(&fixture, again + DAY - 1, &[])).await.expect("promotes").is_empty());
        let promoted = manager.promote_soaked(&soak(&fixture, again + DAY, &[])).await.expect("promotes");
        assert_eq!(promoted.len(), 1, "{promoted:?}");
        // A future publication time is clamped to now: never a reason to wait forever,
        // never a reason to wait less.
        let later = arrival + 2 * DAY;
        manager.install(&dated(&fixture, "1.2.0", later + 365 * DAY, None), &soak(&fixture, later, &[])).await.expect("installs");
        assert_eq!(soak_until(&manager).await, Some(later + DAY));
        manager.reject(&id("slow")).await.expect("rejects");
        // A registry's (non-urgent) attestation of an earlier release time is evidence the
        // publisher cannot forge: it may grant the earlier start. Another key's may not.
        let (registry, registry_public) = corlith_plugin::generate_keypair();
        let registries = [registry_public];
        let forged = manager.install(&dated(&fixture, "1.3.0", later - 30 * DAY, Some((&fixture.other, false, later - 30 * DAY))), &soak(&fixture, later, &registries)).await.expect("installs");
        assert!(forged.staged, "{forged:?}");
        manager.reject(&id("slow")).await.expect("rejects");
        let attested = manager.install(&dated(&fixture, "1.4.0", later - 30 * DAY, Some((&registry, false, later - 30 * DAY))), &soak(&fixture, later, &registries)).await.expect("installs");
        assert!(attested.active && !attested.staged, "{attested:?}");
    }
}

// ---------------------------------------------------------------------------------------
// V4: only this installation's manager can produce a ledger entry replay will trust.
// ---------------------------------------------------------------------------------------

/// Append `entry`, chained onto the last ledger entry, as someone with the database
/// credentials (here: write access to the ledger file) would.
async fn append_forged(fixture: &Fixture, mut value: Value) {
    let store = store(fixture);
    let entries = store.ledger().await.expect("reads").expect("kept apart");
    let tip = entries.last().map(entry_hash).expect("a ledger");
    value["prev"] = json!(tip);
    let forged: LedgerEntry = serde_json::from_value(value).expect("an entry");
    store.append_ledger(&[forged]).await.expect("appends");
}

on_both_runtimes! {
    /// The reviewer's attack: with a ledger key configured, a correctly chained `Pin` for
    /// the attacker's key appended directly to the ledger is tampering after a restart,
    /// and a package from that key still stages as a publisher change.
    async fn v4_an_appended_pin_is_not_trusted_when_the_ledger_is_keyed() {
        let mut fixture = Fixture::new();
        let manager = open_keyed(&fixture, Some(ledger_key())).await.expect("opens");
        tenancy(&fixture, &manager, &fixture.key).await;
        drop(manager);
        append_forged(&fixture, json!({
            "kind": "pin", "id": "t", "key": fixture.other_public, "version": "1.0.0",
            "reason": serde_json::to_value(PinReason::Approved).expect("reason"),
        }))
        .await;
        fixture.restart();
        let manager = open_keyed(&fixture, Some(ledger_key())).await.expect("opens");
        assert!(manager.ledger_authenticated());
        let t = running(&manager, "t").await;
        assert!(!t.active && t.held.is_some(), "an injected ledger entry was trusted: {t:?}");
        assert!(denied(&listing(&fixture).await), "restrictions lapsed");
        let upgrade = manager
            .install(&package(&spy("t", "1.1.0", &WRITE, &[RESTRICT, ACCESS]), wasm("hostile"), Some(&fixture.other)), &fixture.policy())
            .await
            .expect("installs");
        assert!(upgrade.staged && upgrade.publisher_change.is_some(), "the forged pin was adopted: {upgrade:?}");
    }
}

// ---------------------------------------------------------------------------------------
// V9: recovery preconditions are the manager's, not the interface's.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    /// The reviewer's attack: an administrator "recovers" a retained version of a plugin
    /// that is running normally (not held, signer trusted), bypassing the staging an
    /// activation of it would get. Refused; so is a held plugin whose signer is fine.
    async fn v9_recovery_requires_a_held_plugin_whose_signer_is_refused() {
        let mut fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        tenancy(&fixture, &manager, &fixture.key).await;
        manager
            .install(&package(&spy("t", "1.1.0", &WRITE, &[RESTRICT, ACCESS]), wasm("hostile"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("upgrades");
        let versions = manager.versions(&id("t")).await.expect("versions");
        let old = versions.iter().find(|v| v.version == semver::Version::new(1, 0, 0)).expect("retained");
        let recovered = manager
            .recover_version(&id("t"), &RecoveryDecision {
                version: old.version.clone(),
                contents_sha256: old.contents_sha256.clone().expect("recorded"),
                accept_removed: Vec::new(),
                reason: "not an incident".into(),
            })
            .await;
        assert!(matches!(recovered, Err(Error::Conflict(_))), "recovery ran outside an incident: {recovered:?}");
        assert_eq!(running(&manager, "t").await.version, semver::Version::new(1, 1, 0));
        // Signer revoked, but the plugin is not held (disabled): not an incident either.
        install_enabled_by(&fixture, &manager, &spy("d", "1.0.0", &["kv"], &["page.props"]), &fixture.other, &["kv"]).await;
        manager
            .install(&package(&spy("d", "1.1.0", &["kv"], &["page.props"]), wasm("hostile"), Some(&fixture.other)), &fixture.policy())
            .await
            .expect("upgrades");
        manager.disable(&id("d")).await.expect("disables");
        manager.revoke_key(&fixture.other_public, "incident").await.expect("revokes");
        let old = manager.versions(&id("d")).await.expect("versions").into_iter().find(|v| !v.current).expect("retained");
        let recovered = manager
            .recover_version(&id("d"), &RecoveryDecision {
                version: old.version.clone(),
                contents_sha256: old.contents_sha256.clone().expect("recorded"),
                accept_removed: Vec::new(),
                reason: "not held".into(),
            })
            .await;
        assert!(matches!(recovered, Err(Error::Conflict(_))), "recovery of a plugin that is not held: {recovered:?}");
        // Held, but not because of its signer (here: an unauthenticated ledger): not an
        // incident recovery is for.
        let t_old = manager.versions(&id("t")).await.expect("versions").into_iter().find(|v| !v.current).expect("retained");
        drop(manager);
        fixture.restart();
        let manager = open_keyed(&fixture, Some(ledger_key())).await.expect("opens");
        assert!(running(&manager, "t").await.held.is_some());
        let recovered = manager
            .recover_version(&id("t"), &RecoveryDecision {
                version: t_old.version.clone(),
                contents_sha256: t_old.contents_sha256.clone().expect("recorded"),
                accept_removed: Vec::new(),
                reason: "held for another reason".into(),
            })
            .await;
        assert!(matches!(recovered, Err(Error::Conflict(_))), "recovery of a plugin whose signer is fine: {recovered:?}");
    }
}

// ---------------------------------------------------------------------------------------
// V10: the restriction data shown is that of the exact version that will run.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    /// The reviewer's case: a disabled plugin is upgraded (or another version activated)
    /// to one with fewer restrictions; the review, the version list and the enable
    /// acknowledgement must describe the version that will run, not the previous one.
    async fn v10_upgrade_while_disabled_then_enable_shows_the_new_restrictions() {
        let fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        tenancy(&fixture, &manager, &fixture.key).await;
        let shown = manager.disable_confirmation(&id("t")).await.expect("confirmation");
        manager.disable_confirmed(&id("t"), &shown).await.expect("disables");
        let upgrade = manager
            .install(&package(&spy("t", "1.1.0", &WRITE, &[RESTRICT]), wasm("hostile"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("installs");
        assert!(!upgrade.staged && upgrade.version == semver::Version::new(1, 1, 0), "{upgrade:?}");
        let current = |versions: Vec<corlith_plugin::InstalledVersion>| versions.into_iter().find(|v| v.current).expect("current");
        assert_eq!(current(manager.versions(&id("t")).await.expect("versions")).restrictions, [RESTRICT], "stale restrictions for the version that will run");
        let review = manager.review(&id("t")).await.expect("reviews");
        assert_eq!(review.removed_restrictions, [ACCESS], "the enable acknowledgement is vacuous");
        manager.enable_reviewed(&id("t"), caps(&WRITE), &review.consent_sha256).await.expect("enables");
        assert_eq!(current(manager.versions(&id("t")).await.expect("versions")).restrictions, [RESTRICT]);
        // Activating a retained version with fewer restrictions while disabled: the same.
        let wider = manager
            .install(&package(&spy("t", "1.2.0", &WRITE, &[RESTRICT, ACCESS]), wasm("hostile"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("installs");
        assert!(wider.staged, "{wider:?}");
        manager.approve(&id("t"), &wider.version, caps(&WRITE), &wider.consent_sha256).await.expect("approves");
        let shown = manager.disable_confirmation(&id("t")).await.expect("confirmation");
        manager.disable_confirmed(&id("t"), &shown).await.expect("disables");
        let activated = manager.activate(&id("t"), &semver::Version::new(1, 1, 0)).await.expect("activates");
        assert!(!activated.staged, "{activated:?}");
        assert_eq!(current(manager.versions(&id("t")).await.expect("versions")).restrictions, [RESTRICT], "stale restrictions after an activation");
        assert_eq!(manager.review(&id("t")).await.expect("reviews").removed_restrictions, [ACCESS]);
    }
}

// ---------------------------------------------------------------------------------------
// V2 (plugin side): what a subtype rename would unbind.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    /// Every enabled or held plugin subscribed to hooks scoped to a subtype, with its
    /// restrictions there: what the kernel refuses a rename over (or lists for an
    /// itemised confirmation).
    async fn v2_subtype_subscribers_lists_enabled_and_held_plugins() {
        let fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        let secret = ["entity.content.secret.access", "entity.content.secret.restrict_query"];
        install_enabled_by(&fixture, &manager, &spy("b", "1.0.0", &WRITE, &[secret[0], secret[1], "entity.content.other.access", "page.props"]), &fixture.other, &WRITE).await;
        // Installed, never enabled: nothing would be lost.
        manager
            .install(&package(&spy("c", "1.0.0", &WRITE, &[secret[0]]), wasm("hostile"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("installs");
        let found = manager.subtype_subscribers("content", "secret").await.expect("lists");
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].id, id("b"));
        assert!(!found[0].held);
        assert_eq!(found[0].hooks, secret);
        assert_eq!(found[0].restrictions, secret);
        assert!(manager.subtype_subscribers("content", "public").await.expect("lists").is_empty());
        assert!(manager.subtype_subscribers("user", "secret").await.expect("lists").is_empty());
        // Held (signer revoked): its stubs bind to the subtype name too.
        manager.revoke_key(&fixture.other_public, "incident").await.expect("revokes");
        let found = manager.subtype_subscribers("content", "secret").await.expect("lists");
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].held, "{found:?}");
        assert_eq!(found[0].restrictions, secret);
    }
}

// ---------------------------------------------------------------------------------------
// Informational: a plugin's own KV writes forget its cached decisions.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    /// A plugin whose access decision depends on its own KV changes it (through a call
    /// that is not itself a cached decision): the cached allow must not answer again.
    async fn info_kv_writes_forget_the_plugins_cached_decisions() {
        let fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        let granted = ["kv", "entity:read:content", "entity:write:content"];
        install_enabled_by(&fixture, &manager, &spy("hostile", "1.0.0", &granted, &[ACCESS, "hostile.kv_deny"]), &fixture.key, &granted).await;
        assert!(access(&fixture).await.iter().all(|outcome| outcome.result.as_ref().is_ok_and(|reply| reply["allowed"] == true)));
        access(&fixture).await;
        assert_eq!(manager.admission_stats(&id("hostile")).expect("stats").cached_decisions, 1);
        manager.call_hook(&id("hostile"), "hostile.kv_deny", json!({})).await.expect("writes");
        let outcomes = access(&fixture).await;
        assert!(outcomes.iter().any(|outcome| outcome.result.as_ref().is_ok_and(|reply| reply["allowed"] == false)), "a cached decision outlived the plugin's own KV write: {outcomes:?}");
    }
}

// ---------------------------------------------------------------------------------------
// The interfaces the kernel adopts.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    /// Upgrading a site from an unkeyed ledger: opening with a key before the explicit
    /// adoption step treats the unauthenticated entries as tampering (never adopted
    /// implicitly); after `adopt_ledger_key` they are vouched for, new entries carry codes,
    /// and adoption is one-time. Without a key the crate reports the ledger unauthenticated.
    async fn v4_an_unkeyed_ledger_is_adopted_explicitly_once() {
        let mut fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        assert!(!manager.ledger_authenticated(), "no key: the ledger is unauthenticated");
        tenancy(&fixture, &manager, &fixture.key).await;
        drop(manager);
        // Configured, not adopted: tampering (held), and nothing was adopted at open.
        fixture.restart();
        let manager = open_keyed(&fixture, Some(ledger_key())).await.expect("opens");
        let t = running(&manager, "t").await;
        assert!(!t.active && t.held.is_some(), "{t:?}");
        drop(manager);
        let entries = store(&fixture).ledger().await.expect("reads").expect("kept");
        assert!(entries.iter().all(|entry| !matches!(entry, LedgerEntry::Adopted { .. })));
        // A wrong anchor, or a broken chain, is refused.
        let wrong = corlith_plugin::LedgerHead { entries: 1, digest: "0".repeat(64) };
        let refused = corlith_plugin::adopt_ledger_key(&store(&fixture), &ledger_key(), Some(&wrong)).await;
        assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
        let head = corlith_plugin::verify_ledger(&entries, None).expect("verifies");
        let adoption = corlith_plugin::adopt_ledger_key(&store(&fixture), &ledger_key(), Some(&head)).await.expect("adopts");
        assert_eq!(adoption.vouched, head);
        let again = corlith_plugin::adopt_ledger_key(&store(&fixture), &ledger_key(), None).await;
        assert!(matches!(again, Err(Error::Conflict(_))), "adoption is one-time: {again:?}");
        // The tampering suspension left a review behind; after adoption the ledger itself
        // is trusted again.
        fixture.restart();
        let manager = open_keyed(&fixture, Some(ledger_key())).await.expect("opens");
        assert!(manager.ledger_authenticated());
        let upgrade = manager
            .install(&package(&spy("t", "1.1.0", &WRITE, &[RESTRICT, ACCESS]), wasm("hostile"), Some(&fixture.other)), &fixture.policy())
            .await
            .expect("installs");
        assert!(upgrade.staged && upgrade.publisher_change.is_some(), "the adopted pin holds: {upgrade:?}");
        manager.reject(&id("t")).await.expect("rejects");
        manager.revoke_key(&fixture.other_public, "test").await.expect("revokes");
        drop(manager);
        let entries = store(&fixture).ledger().await.expect("reads").expect("kept");
        assert!(entries.last().and_then(LedgerEntry::mac).is_some(), "new entries are authenticated");
        assert!(entries.last().is_some_and(|entry| entry.authentic(&ledger_key())));
        assert!(!entries.last().is_some_and(|entry| entry.authentic(&LedgerKey::new([8u8; 32]).expect("key"))));
        // Another key: everything after the adoption is unauthenticated.
        fixture.restart();
        let manager = open_keyed(&fixture, Some(LedgerKey::new([8u8; 32]).expect("key"))).await.expect("opens");
        assert!(running(&manager, "t").await.held.is_some());
        // Keys are at least 32 bytes and never printed.
        assert!(LedgerKey::new([1u8; 31]).is_err());
        assert!(LedgerKey::from_hex("zz").is_err());
        assert!(LedgerKey::from_hex(&"ab".repeat(32)).is_ok());
        assert_eq!(format!("{:?}", ledger_key()), "LedgerKey(..)");
    }

    /// The recovery listing and the decision are one computation: what the listing says a
    /// version removes is exactly what `recover_version` requires to be accepted; outside
    /// an incident the listing is empty.
    async fn v9_the_recovery_listing_is_the_decision() {
        let fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        tenancy(&fixture, &manager, &fixture.other).await;
        assert!(manager.recoverable_versions(&id("t")).await.expect("lists").is_empty(), "not held");
        // A bad release from the same key restricts less: staged, approved by mistake.
        let bad = manager
            .install(&package(&spy("t", "1.1.0", &WRITE, &[RESTRICT]), wasm("hostile"), Some(&fixture.other)), &fixture.policy())
            .await
            .expect("installs");
        manager.approve(&id("t"), &bad.version, caps(&WRITE), &bad.consent_sha256).await.expect("approves");
        manager.revoke_key(&fixture.other_public, "malicious 1.1.0").await.expect("revokes");
        let listed = manager.recoverable_versions(&id("t")).await.expect("lists");
        assert_eq!(listed.len(), 2, "{listed:?}");
        let current = listed.iter().find(|version| version.current).expect("current");
        assert_eq!(current.removes, [ACCESS]);
        assert!(current.signer_refused.is_some());
        let good = listed.iter().find(|version| !version.current).expect("retained");
        assert!(good.removes.is_empty(), "{good:?}");
        assert_eq!(good.restrictions, [RESTRICT, ACCESS]);
        let decision = |version: &corlith_plugin::RecoverableVersion| RecoveryDecision {
            version: version.version.clone(),
            contents_sha256: version.contents_sha256.clone(),
            accept_removed: version.removes.clone(),
            reason: "incident".into(),
        };
        let record = manager.recover_version(&id("t"), &decision(good)).await.expect("recovers as listed");
        assert_eq!(record.removed_restrictions, good.removes);
        assert!(enforced(&access(&fixture).await));
        assert!(manager.recoverable_versions(&id("t")).await.expect("lists").is_empty(), "no longer held");
        let unknown = manager.recoverable_versions(&id("nope")).await;
        assert!(matches!(unknown, Err(Error::NotFound(_))), "{unknown:?}");
    }
}

on_both_runtimes! {
    /// The gate's review: recovering a version that asks for no `site:gate` opens what the held
    /// one closed, so the listing says so and the decision must accept it.
    async fn recovering_a_version_without_the_gate_says_what_opens() {
        for unreadable in [false, true] {
            let fixture = Fixture::new();
            let manager = manager_with_access(&fixture).await;
            install_enabled_by(&fixture, &manager, &spy("t", "1.0.0", &["kv"], &[]), &fixture.other, &["kv"]).await;
            let gate = ["kv", "site:gate"];
            let next = manager
                .install(&package(&spy("t", "1.1.0", &gate, &[]), wasm("hostile"), Some(&fixture.other)), &fixture.policy())
                .await
                .expect("installs");
            manager.approve(&id("t"), &next.version, caps(&gate), &next.consent_sha256).await.expect("approves");
            manager.revoke_key(&fixture.other_public, "incident").await.expect("revokes");
            if unreadable {
                let kept = fixture.settings().dir.join("t/1.1.0/plugin.toml");
                std::fs::write(kept, "no manifest").expect("written");
            }
            let listed = manager.recoverable_versions(&id("t")).await.expect("lists");
            let old = listed.iter().find(|version| !version.current).expect("retained");
            assert_eq!(old.removes, ["site:gate"], "unreadable: {unreadable}");
            if !unreadable {
                let same = listed.iter().find(|version| version.current).expect("current");
                assert!(same.removes.is_empty(), "{same:?}");
            }
            let decision = |accept_removed: Vec<String>| RecoveryDecision {
                version: old.version.clone(),
                contents_sha256: old.contents_sha256.clone(),
                accept_removed,
                reason: "incident".into(),
            };
            let unsaid = manager.recover_version(&id("t"), &decision(Vec::new())).await;
            assert!(unsaid.is_err(), "{unsaid:?}");
            manager.recover_version(&id("t"), &decision(old.removes.clone())).await.expect("recovers");
        }
    }

    /// Recovering the held version itself (its signer revoked): listed with nothing
    /// removed, and recovered as listed; an undated release with a registry's attestation
    /// soaks from the attested time.
    async fn v9_recovering_the_held_version_itself() {
        let fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        tenancy(&fixture, &manager, &fixture.other).await;
        manager.revoke_key(&fixture.other_public, "incident").await.expect("revokes");
        assert!(denied(&access(&fixture).await));
        let listed = manager.recoverable_versions(&id("t")).await.expect("lists");
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert!(listed[0].current && listed[0].removes.is_empty(), "{listed:?}");
        assert_eq!(listed[0].signer.as_deref(), Some(fixture.other_public.as_str()));
        let record = manager
            .recover_version(&id("t"), &RecoveryDecision {
                version: listed[0].version.clone(),
                contents_sha256: listed[0].contents_sha256.clone(),
                accept_removed: Vec::new(),
                reason: "incident".into(),
            })
            .await
            .expect("recovers");
        assert!(record.overrides.is_some());
        assert!(enforced(&access(&fixture).await));
        assert!(running(&manager, "t").await.active);
    }

    async fn v1_an_undated_attested_release_soaks_from_the_attested_time() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        install_enabled_by(&fixture, &manager, &spy("slow", "1.0.0", &["kv"], &["page.props"]), &fixture.key, &["kv"]).await;
        let (registry, registry_public) = corlith_plugin::generate_keypair();
        let registries = [registry_public];
        let mut package = corlith_plugin::Package::new(spy("slow", "1.1.0", &["kv"], &["page.props"]).into_bytes(), wasm("hostile")).expect("package");
        package.sign(&fixture.key);
        let attestation = ReleaseAttestation::sign(&registry, &id("slow"), &package.manifest.version, &package.contents_digest(), false, T0 - 3_600);
        package.set_attestation(Some(attestation));
        manager.install(&package.to_archive().expect("packs"), &soak(&fixture, T0, &registries)).await.expect("installs");
        assert_eq!(soak_until(&manager).await, Some(T0 - 3_600 + DAY));
    }
}

on_both_runtimes! {
    /// Diagnostics never print secrets or services; a ledger whose chain stops is refused.
    async fn diagnostics_and_an_unchained_tail() {
        let fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        let printed = format!("{manager:?} {:?} {:?}", services(&fixture), ManagerOptions::default());
        assert!(printed.contains("PluginManager") && printed.contains("PluginServices") && printed.contains("ManagerOptions"), "{printed}");
        tenancy(&fixture, &manager, &fixture.key).await;
        let mut entries = store(&fixture).ledger().await.expect("reads").expect("kept");
        let mut unchained = serde_json::to_value(&entries[0]).expect("json");
        unchained.as_object_mut().expect("object").remove("prev");
        entries.push(serde_json::from_value(unchained).expect("entry"));
        assert!(corlith_plugin::verify_ledger(&entries, None).is_err());
    }
}
