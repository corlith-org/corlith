//! Exploit tests for the plugin-crate findings of the eighth security review
//! (`docs/security/reviews/2026-12-14-eighth-review.md`): Y10, Y11, Y12, and the X13 test it
//! asks for (a revocation taken while a ledger adoption waits is in force after it). Each test
//! performs the attack and asserts that it fails; the test names carry the finding id.

mod common;

use std::sync::Arc;

use common::{Fixture, caps, id, package, test_limits, wasm};
use corlith_core::{Error, Result};
use corlith_plugin::hook_policy::{Effect, HookPolicy};
use corlith_plugin::{
    AdoptionDecision, InstalledPlugin, JsonFileStateStore, LedgerEntry, LedgerHead, LedgerKey,
    ManagerOptions, Package, PluginManager, PluginServices, PluginStateStore, RotationStatement,
    Runtime, TrustAnchors, entry_hash,
};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};

const RESTRICT: &str = "entity.content.restrict_query";
const ACCESS: &str = "entity.content.access";
const WRITE: [&str; 3] = ["kv", "entity:read:content", "entity:write:content"];

fn manifest_for(
    id: &str,
    version: &str,
    api: &str,
    capabilities: &[&str],
    hooks: &[&str],
) -> String {
    let list = capabilities
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let mut text = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"{version}\"\napi_version = \"{api}\"\n\
         capabilities = [{list}]\n"
    );
    for hook in hooks {
        text.push_str(&format!("\n[[hooks]]\nname = \"{hook}\"\n"));
    }
    text
}

fn spy(id: &str, version: &str, capabilities: &[&str], hooks: &[&str]) -> String {
    manifest_for(id, version, "0.3", capabilities, hooks)
}

async fn listed(manager: &PluginManager, name: &str) -> InstalledPlugin {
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

async fn open(
    fixture: &Fixture,
    key: Option<LedgerKey>,
    head: Option<&LedgerHead>,
) -> Result<PluginManager> {
    PluginManager::open_authenticated(
        &fixture.settings(),
        PluginServices {
            runtime: Runtime::shared().expect("runtime"),
            host: fixture.host.clone(),
            hooks: fixture.hooks.clone(),
            permissions: fixture.permissions.clone(),
            state: Arc::new(store(fixture)),
        },
        ManagerOptions {
            limits: Some(test_limits()),
            hook_policy: Some(access_policy()),
            clock: None,
            ..ManagerOptions::default()
        },
        TrustAnchors {
            ledger_head: head.cloned(),
            ..TrustAnchors::default()
        },
        key,
    )
    .await
}

fn ledger_key() -> LedgerKey {
    LedgerKey::new([7u8; 32]).expect("key")
}

async fn install_enabled_by(
    fixture: &Fixture,
    manager: &PluginManager,
    text: &str,
    component: Vec<u8>,
    key: &SigningKey,
    granted: &[&str],
) {
    let installed = manager
        .install(&package(text, component, Some(key)), &fixture.policy())
        .await
        .expect("installs");
    manager
        .enable(&installed.id, caps(granted))
        .await
        .expect("enables");
}

// ---------------------------------------------------------------------------------------
// Y10: rejecting a candidate does not drop the structure notes that concern it.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    /// The reviewer's attack: a running plugin's staged candidate would restrict `content` at
    /// type level; a field of a subtype is deleted meanwhile, which notes it. A limited actor
    /// rejects the candidate and stages the same release again: approving it must still list
    /// the structure change, so it cannot be approved without acknowledging it.
    async fn y10_reject_and_restage_still_lists_the_structure_note() {
        let fixture = Fixture::new();
        let manager = open(&fixture, None, None).await.expect("opens");
        install_enabled_by(&fixture, &manager, &spy("u", "1.0.0", &WRITE, &[]), wasm("hostile"), &fixture.key, &WRITE).await;
        let candidate = package(&spy("u", "1.1.0", &WRITE, &[ACCESS]), wasm("hostile"), Some(&fixture.key));
        assert!(manager.install(&candidate, &fixture.policy()).await.expect("installs").staged);
        let change = "the field `content.article.owner` was deleted";
        let noted = manager.note_structure_change("content", "article", change).await.expect("notes");
        assert_eq!(noted.len(), 1, "{noted:?}");
        let lists = |review: &corlith_plugin::PluginReview| {
            review.removed_restrictions.iter().any(|item| item.starts_with(change))
        };
        assert!(lists(&manager.review_candidate(&id("u")).await.expect("reviews")));

        manager.reject(&id("u")).await.expect("rejects");
        let again = manager.install(&candidate, &fixture.policy()).await.expect("installs again");
        assert!(again.staged, "{again:?}");
        let review = manager.review_candidate(&id("u")).await.expect("reviews");
        assert!(
            lists(&review),
            "Y10: rejecting and staging the release again dropped the structure note: {:?}",
            review.removed_restrictions
        );
        // Approving acknowledges it; then it is gone.
        manager
            .approve(&id("u"), &review.version, caps(&WRITE), &review.consent_sha256)
            .await
            .expect("approves");
        assert!(manager.structure_notes(&id("u")).await.expect("notes").is_empty());
    }
}

// ---------------------------------------------------------------------------------------
// Y11: a listing never writes, even after a probation failed.
// ---------------------------------------------------------------------------------------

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

/// The plugin state and the ledger as stored.
fn stored(fixture: &Fixture) -> (Vec<u8>, Vec<u8>) {
    let state = fixture.root.path().join("plugins.json");
    let ledger = store(fixture).ledger_path();
    (
        std::fs::read(state).unwrap_or_default(),
        std::fs::read(ledger).unwrap_or_default(),
    )
}

on_both_runtimes! {
    /// A version fails its probation (it traps on real calls and is swapped back out at once).
    /// Listing the plugins afterwards (what the kernel does under the gate's lock during a
    /// configuration import, and on every plugins page) must write nothing: the rollback is
    /// recorded by the next gated step (maintenance, or any lifecycle change).
    async fn y11_a_listing_after_a_failed_probation_writes_nothing() {
        let fixture = Fixture::new();
        let manager = open(&fixture, None, None).await.expect("opens");
        let old = manifest_for("t", "1.0.0", "0.1", &WRITE, &[ACCESS]);
        install_enabled_by(&fixture, &manager, &old, wasm("legacy"), &fixture.key, &WRITE).await;
        let upgrade = manager
            .install(&package(&spy("t", "1.1.0", &WRITE, &[ACCESS]), wasm("hostile"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("installs");
        assert!(upgrade.active && !upgrade.staged, "{upgrade:?}");
        let mut trapping = access_payload();
        trapping["trap"] = json!(true);
        let mut rolled_back = false;
        for _ in 0..10 {
            let outcomes = fixture.hooks.dispatch(ACCESS, &trapping).await;
            if outcomes.iter().all(|outcome| outcome.result.is_ok()) {
                rolled_back = true;
                break;
            }
        }
        assert!(rolled_back, "the trapping version was never swapped out");

        let before = stored(&fixture);
        let listing = manager.list().await.expect("lists");
        assert_eq!(listing.len(), 1);
        assert!(
            stored(&fixture) == before,
            "Y11: listing the plugins wrote the plugin state or the ledger (outside the gate)"
        );
        // The gated step records it.
        let events = manager.enforce_probation().await;
        assert_eq!(events.len(), 1, "{events:?}");
        let t = listed(&manager, "t").await;
        assert_eq!(t.version, semver::Version::new(1, 0, 0), "{t:?}");
        assert!(t.candidate.is_some_and(|candidate| candidate.version == semver::Version::new(1, 1, 0)));
    }
}

// ---------------------------------------------------------------------------------------
// Y12: after a ledger gap, a pin may be stale; installs count as a publisher change.
// ---------------------------------------------------------------------------------------

/// `t` signed by the fixture's key K1, then a rotation to K2 (both pinned in turn).
async fn rotated(fixture: &Fixture, manager: &PluginManager) {
    install_enabled_by(
        fixture,
        manager,
        &spy("t", "1.0.0", &WRITE, &[RESTRICT, ACCESS]),
        wasm("hostile"),
        &fixture.key,
        &WRITE,
    )
    .await;
    let mut rotated = Package::new(
        spy("t", "1.1.0", &WRITE, &[RESTRICT, ACCESS]).into_bytes(),
        wasm("hostile"),
    )
    .expect("package");
    rotated.set_rotation(Some(RotationStatement::sign(
        &fixture.key,
        &id("t"),
        &fixture.other_public,
    )));
    rotated.sign(&fixture.other);
    let upgrade = manager
        .install(&rotated.to_archive().expect("packs"), &fixture.policy())
        .await
        .expect("rotates");
    assert!(
        upgrade.active && upgrade.publisher_change.is_none(),
        "{upgrade:?}"
    );
}

on_both_runtimes! {
    /// Someone who can write the database deletes the K2 rotation pin from the middle of an
    /// authenticated ledger. Replay keeps the K1 pin before the gap, so a release signed by the
    /// rotated-away key K1 must not install as the same publisher: it is a publisher change
    /// (full authority, itemised acknowledgement), and the review says the pin may be stale.
    async fn y12_after_a_removed_rotation_an_old_key_release_is_a_publisher_change() {
        let mut fixture = Fixture::new();
        let manager = open(&fixture, Some(ledger_key()), None).await.expect("opens");
        rotated(&fixture, &manager).await;
        manager.revoke_key(&"cd".repeat(32), "later").await.expect("revokes");
        drop(manager);
        let path = store(&fixture).ledger_path();
        let text = std::fs::read_to_string(&path).expect("reads");
        let kept: Vec<&str> = text
            .lines()
            .filter(|line| !(line.contains("\"kind\":\"pin\"") && line.contains(&fixture.other_public)))
            .collect();
        assert_eq!(kept.len() + 1, text.lines().count(), "exactly the K2 pin is removed");
        std::fs::write(&path, format!("{}\n", kept.join("\n"))).expect("writes");
        fixture.restart();
        let manager = open(&fixture, Some(ledger_key()), None).await.expect("opens");
        let old_key = manager
            .install(
                &package(&spy("t", "1.2.0", &WRITE, &[RESTRICT, ACCESS]), wasm("hostile"), Some(&fixture.key)),
                &fixture.policy(),
            )
            .await
            .expect("installs, for review");
        assert!(!old_key.active, "{old_key:?}");
        assert!(
            old_key.publisher_change.is_some(),
            "Y12: a release signed by the rotated-away key installs as the same publisher after \
             the rotation pin was removed: {old_key:?}"
        );
        // Installed held, or staged beside the held version: either way its review says so.
        let review = if old_key.staged {
            manager.review_candidate(&id("t")).await.expect("reviews")
        } else {
            manager.review(&id("t")).await.expect("reviews")
        };
        assert!(review.publisher_change.is_some(), "{review:?}");
        assert!(
            review.reasons.iter().any(|reason| reason.contains("may be stale")),
            "Y12: the review does not say the pinned publisher may be stale: {:?}",
            review.reasons
        );
    }
}

// ---------------------------------------------------------------------------------------
// X13 (seventh review): a revocation taken while an adoption waits is in force after it.
// ---------------------------------------------------------------------------------------

/// Append `value` as the next ledger entry, chained (and positioned) onto the last one.
async fn append_forged(fixture: &Fixture, mut value: Value) -> String {
    let store = store(fixture);
    let entries = store.ledger().await.expect("reads").expect("kept apart");
    let last = entries.last().expect("a ledger");
    value["prev"] = json!(entry_hash(last));
    if last.seq().is_some() {
        value["seq"] = json!(entries.len());
    }
    let forged: LedgerEntry = serde_json::from_value(value).expect("an entry");
    let hash = entry_hash(&forged);
    store.append_ledger(&[forged]).await.expect("appends");
    hash
}

on_both_runtimes! {
    /// A site waits for its ledger key to be adopted; meanwhile a trusted publisher's key is
    /// revoked (an incident), and the site restarts before the operator decides. After the
    /// adoption the revocation is in force (a release signed by that key is refused) and is
    /// in the ledger as an authenticated entry, also after another restart.
    async fn x13_a_revocation_while_an_adoption_waits_is_in_force_after_it() {
        let mut fixture = Fixture::new();
        let manager = open(&fixture, None, None).await.expect("opens");
        install_enabled_by(&fixture, &manager, &spy("t", "1.0.0", &WRITE, &[ACCESS]), wasm("hostile"), &fixture.key, &WRITE).await;
        let head = manager.ledger_head().await.expect("head").expect("kept");
        drop(manager);
        let forged = append_forged(
            &fixture,
            json!({"kind": "pin", "id": "t", "key": fixture.other_public, "version": "1.0.0", "reason": "approved"}),
        )
        .await;
        fixture.restart();
        let manager = open(&fixture, Some(ledger_key()), Some(&head)).await.expect("opens");
        assert!(manager.ledger_adoption_pending());
        let revoked = fixture.other_public.to_ascii_lowercase();
        manager.revoke_key(&revoked, "incident").await.expect("revokes while it waits");
        drop(manager);
        // A restart before the operator decides.
        fixture.restart();
        let manager = open(&fixture, Some(ledger_key()), Some(&head)).await.expect("opens");
        assert!(manager.ledger_adoption_pending());
        assert!(manager.revoked_keys().await.contains_key(&revoked), "the revocation was lost at the restart");
        drop(manager);

        let decision = AdoptionDecision { accept: Vec::new(), reject: vec![forged] };
        corlith_plugin::adopt_ledger_key_decided(&store(&fixture), &ledger_key(), Some(&head), &decision)
            .await
            .expect("adopts");
        for round in 0..2 {
            fixture.restart();
            let manager = open(&fixture, Some(ledger_key()), None).await.expect("opens");
            assert!(!manager.ledger_adoption_pending());
            assert!(manager.revoked_keys().await.contains_key(&revoked), "round {round}: not revoked");
            let entries = store(&fixture).ledger().await.expect("reads").expect("kept");
            assert!(
                entries.iter().any(|entry| matches!(entry, LedgerEntry::Revocation { key, .. } if *key == revoked)
                    && entry.authentic(&ledger_key())),
                "round {round}: X13: the revocation is not an authenticated ledger entry after the adoption"
            );
            corlith_plugin::verify_ledger(&entries, None).expect("one chain");
            let refused = manager
                .install(&package(&spy("n", "1.0.0", &["kv"], &[]), wasm("hostile"), Some(&fixture.other)), &fixture.policy())
                .await;
            assert!(
                matches!(refused, Err(Error::AccessDenied(_))),
                "round {round}: X13: a release signed by the key revoked while the adoption waited \
                 was not refused: {refused:?}"
            );
        }
    }
}
