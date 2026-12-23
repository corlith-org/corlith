//! Exploit tests for the plugin-crate findings of the sixth security review
//! (`docs/security/reviews/2026-12-13-sixth-review.md`): W2, W3, W4, W5 and W7 (plugin
//! side). Each test performs the attack the review describes and asserts that it fails;
//! the test names carry the finding id.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{Fixture, caps, id, package, test_limits, wasm};
use corlith_core::{Error, Result};
use corlith_plugin::hook_policy::{Effect, HookPolicy};
use corlith_plugin::{
    InstallPolicy, InstalledPlugin, JsonFileStateStore, LedgerEntry, LedgerKey, ManagerOptions,
    Package, PluginManager, PluginServices, PluginStateStore, ReleaseAgePolicy, RotationStatement,
    Runtime, TrustAnchors, UndatedRelease, entry_hash,
};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};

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

async fn open_keyed(fixture: &Fixture, key: Option<LedgerKey>) -> Result<PluginManager> {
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
        TrustAnchors::default(),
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

/// The tenancy plugin `t` 1.0: restricts listings and access to `content`.
async fn tenancy(fixture: &Fixture, manager: &PluginManager, key: &SigningKey) {
    install_enabled_by(
        fixture,
        manager,
        &spy("t", "1.0.0", &WRITE, &[RESTRICT, ACCESS]),
        key,
        &WRITE,
    )
    .await;
}

/// Append `value` as the next ledger entry, chained (and positioned, when the ledger
/// records positions) onto the last one, as someone with the store's credentials would.
async fn append_forged(fixture: &Fixture, mut value: Value) {
    let store = store(fixture);
    let entries = store.ledger().await.expect("reads").expect("kept apart");
    let last = entries.last().expect("a ledger");
    value["prev"] = json!(entry_hash(last));
    if serde_json::to_value(last)
        .expect("json")
        .get("seq")
        .is_some()
    {
        value["seq"] = json!(entries.len());
    }
    let forged: LedgerEntry = serde_json::from_value(value).expect("an entry");
    store.append_ledger(&[forged]).await.expect("appends");
}

// ---------------------------------------------------------------------------------------
// W2: the ledger is one linear chain; every entry is bound to its position, once.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    /// The reviewer's attack: pin K1, rotate to K2, then append a byte-identical copy of
    /// the (genuinely authenticated) K1 pin row. After a restart that is tampering, and a
    /// K1-signed package still stages as a publisher change.
    async fn w2_a_replayed_authentic_pin_does_not_re_pin_an_old_key() {
        let mut fixture = Fixture::new();
        let manager = open_keyed(&fixture, Some(ledger_key())).await.expect("opens");
        tenancy(&fixture, &manager, &fixture.key).await;
        let mut rotated = Package::new(spy("t", "1.1.0", &WRITE, &[RESTRICT, ACCESS]).into_bytes(), wasm("hostile")).expect("package");
        rotated.set_rotation(Some(RotationStatement::sign(&fixture.key, &id("t"), &fixture.other_public)));
        rotated.sign(&fixture.other);
        let upgrade = manager.install(&rotated.to_archive().expect("packs"), &fixture.policy()).await.expect("rotates");
        assert!(upgrade.active && upgrade.publisher_change.is_none(), "{upgrade:?}");
        drop(manager);
        // Copy the K1 pin row, byte for byte, to the end of the ledger.
        let path = store(&fixture).ledger_path();
        let text = std::fs::read_to_string(&path).expect("reads");
        let row = text
            .lines()
            .find(|line| line.contains("\"kind\":\"pin\"") && line.contains(&fixture.public_key))
            .expect("the K1 pin row")
            .to_owned();
        std::fs::write(&path, format!("{text}{row}\n")).expect("appends");
        fixture.restart();
        let manager = open_keyed(&fixture, Some(ledger_key())).await.expect("opens");
        let t = running(&manager, "t").await;
        assert!(!t.active && t.held.is_some(), "a replayed ledger entry was not reported as tampering: {t:?}");
        let old_key = manager
            .install(&package(&spy("t", "1.2.0", &WRITE, &[RESTRICT, ACCESS]), wasm("hostile"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("installs");
        assert!(old_key.staged && old_key.publisher_change.is_some(), "the replayed pin re-pinned K1: {old_key:?}");
        // The anchor-free verification reports it too.
        let entries = store(&fixture).ledger().await.expect("reads").expect("kept");
        assert!(corlith_plugin::verify_ledger(&entries, None).is_err());
    }

    /// A ledger written before entries recorded their position stays readable: the next
    /// append records the upgrade point once, and from then on the linear rule applies (an
    /// unpositioned entry after it is tampering).
    async fn w2_a_ledger_from_before_positions_is_upgraded_once() {
        let mut fixture = Fixture::new();
        let manager = open_keyed(&fixture, None).await.expect("opens");
        tenancy(&fixture, &manager, &fixture.key).await;
        drop(manager);
        // Rewrite the ledger as the previous release chained it: no positions.
        let path = store(&fixture).ledger_path();
        let mut lines = Vec::new();
        let mut tip = corlith_plugin::LEDGER_GENESIS.to_owned();
        for entry in store(&fixture).ledger().await.expect("reads").expect("kept") {
            let mut value = serde_json::to_value(&entry).expect("json");
            let object = value.as_object_mut().expect("object");
            object.remove("seq");
            object.insert("prev".into(), json!(tip));
            let legacy: LedgerEntry = serde_json::from_value(value).expect("entry");
            assert!(legacy.seq().is_none());
            tip = entry_hash(&legacy);
            lines.push(serde_json::to_string(&legacy).expect("json"));
        }
        let count = lines.len() as u64;
        std::fs::write(&path, format!("{}\n", lines.join("\n"))).expect("writes");
        fixture.restart();
        let manager = open_keyed(&fixture, None).await.expect("opens");
        assert!(running(&manager, "t").await.active, "an older ledger is still trusted");
        manager.revoke_key(&fixture.other_public, "test").await.expect("revokes");
        let entries = store(&fixture).ledger().await.expect("reads").expect("kept");
        assert!(matches!(&entries[count as usize], LedgerEntry::Upgraded { entries, .. } if *entries == count), "{entries:?}");
        assert_eq!(entries[count as usize].seq(), Some(count));
        assert!(corlith_plugin::verify_ledger(&entries, None).is_ok());
        let upgrades = |entries: &[LedgerEntry]| entries.iter().filter(|entry| matches!(entry, LedgerEntry::Upgraded { .. })).count();
        manager.revoke_key(&"ab".repeat(32), "test").await.expect("revokes");
        let entries = store(&fixture).ledger().await.expect("reads").expect("kept");
        assert_eq!(upgrades(&entries), 1, "the upgrade is recorded once");
        drop(manager);
        // An unpositioned entry after the upgrade point: tampering.
        let mut late = serde_json::to_value(&entries[0]).expect("json");
        late["prev"] = json!(entry_hash(entries.last().expect("entries")));
        let late: LedgerEntry = serde_json::from_value(late).expect("entry");
        store(&fixture).append_ledger(&[late]).await.expect("appends");
        let entries = store(&fixture).ledger().await.expect("reads").expect("kept");
        assert!(corlith_plugin::verify_ledger(&entries, None).is_err());
        fixture.restart();
        let manager = open_keyed(&fixture, None).await.expect("opens");
        assert!(running(&manager, "t").await.held.is_some());
    }
}

// ---------------------------------------------------------------------------------------
// W3: adoption authenticates exactly what the anchor covers.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    /// The reviewer's attack: the head is exported, then a correctly chained pin for the
    /// attacker's key is appended before the operator configures the key. Adoption against
    /// the exported head is refused, naming the surplus entry; nothing is adopted.
    async fn w3_adoption_refuses_entries_appended_after_the_anchored_head() {
        let mut fixture = Fixture::new();
        let manager = open_keyed(&fixture, None).await.expect("opens");
        tenancy(&fixture, &manager, &fixture.key).await;
        let head = manager.ledger_head().await.expect("head").expect("kept");
        drop(manager);
        append_forged(&fixture, json!({
            "kind": "pin", "id": "t", "key": fixture.other_public, "version": "1.0.0", "reason": "approved",
        }))
        .await;
        let refused = corlith_plugin::adopt_ledger_key(&store(&fixture), &ledger_key(), Some(&head)).await;
        assert!(
            matches!(&refused, Err(Error::Conflict(message)) if message.contains(&fixture.other_public)),
            "entries beyond the anchored head were vouched for: {refused:?}"
        );
        let entries = store(&fixture).ledger().await.expect("reads").expect("kept");
        assert!(entries.iter().all(|entry| !matches!(entry, LedgerEntry::Adopted { .. })), "something was adopted");
        assert!(corlith_plugin::ledger_adoption_needed(&store(&fixture), &ledger_key()).await.expect("checks"));
        // The surplus, decoded, is what the operator decides on: here, rejected.
        let surplus = corlith_plugin::ledger_adoption_surplus(&store(&fixture), Some(&head)).await.expect("lists");
        assert_eq!(surplus.len(), 1, "{surplus:?}");
        assert!(surplus[0].summary.contains(&fixture.other_public), "{surplus:?}");
        let partial = corlith_plugin::AdoptionDecision { accept: Vec::new(), reject: Vec::new() };
        let refused = corlith_plugin::adopt_ledger_key_decided(&store(&fixture), &ledger_key(), Some(&head), &partial).await;
        assert!(matches!(refused, Err(Error::Conflict(_))), "an acknowledgement must name every surplus entry: {refused:?}");
        let decision = corlith_plugin::AdoptionDecision { accept: Vec::new(), reject: vec![surplus[0].entry_sha256.clone()] };
        let adoption = corlith_plugin::adopt_ledger_key_decided(&store(&fixture), &ledger_key(), Some(&head), &decision).await.expect("adopts");
        assert_eq!(adoption.rejected, decision.reject);
        fixture.restart();
        let manager = open_keyed(&fixture, Some(ledger_key())).await.expect("opens");
        let t = running(&manager, "t").await;
        assert!(t.active && t.held.is_none(), "a decided adoption leaves the ledger trusted: {t:?}");
        let upgrade = manager
            .install(&package(&spy("t", "1.1.0", &WRITE, &[RESTRICT, ACCESS]), wasm("hostile"), Some(&fixture.other)), &fixture.policy())
            .await
            .expect("installs");
        assert!(upgrade.staged && upgrade.publisher_change.is_some(), "the rejected pin was replayed: {upgrade:?}");
    }

    /// A forged `Adopted` checkpoint neither counts as "already adopted" (which would
    /// block the genuine adoption for good) nor vouches for anything; it is listed as
    /// surplus and the genuine adoption proceeds.
    async fn w3_a_forged_adoption_checkpoint_does_not_block_adoption() {
        let mut fixture = Fixture::new();
        let manager = open_keyed(&fixture, None).await.expect("opens");
        tenancy(&fixture, &manager, &fixture.key).await;
        let head = manager.ledger_head().await.expect("head").expect("kept");
        drop(manager);
        append_forged(&fixture, json!({
            "kind": "adopted", "entries": head.entries, "digest": head.digest, "mac": "00".repeat(32),
        }))
        .await;
        assert!(
            corlith_plugin::ledger_adoption_needed(&store(&fixture), &ledger_key()).await.expect("checks"),
            "a forged adoption checkpoint counted as adopted"
        );
        let surplus = corlith_plugin::ledger_adoption_surplus(&store(&fixture), Some(&head)).await.expect("lists");
        assert_eq!(surplus.len(), 1, "{surplus:?}");
        assert!(surplus[0].summary.contains("adoption"), "{surplus:?}");
        let decision = corlith_plugin::AdoptionDecision { accept: Vec::new(), reject: vec![surplus[0].entry_sha256.clone()] };
        corlith_plugin::adopt_ledger_key_decided(&store(&fixture), &ledger_key(), Some(&head), &decision).await.expect("adopts");
        assert!(!corlith_plugin::ledger_adoption_needed(&store(&fixture), &ledger_key()).await.expect("checks"));
        fixture.restart();
        let manager = open_keyed(&fixture, Some(ledger_key())).await.expect("opens");
        let t = running(&manager, "t").await;
        assert!(t.active && t.held.is_none(), "{t:?}");
    }
}

// ---------------------------------------------------------------------------------------
// W4 / W5: a soak runs only while the release is eligible, and is decided from the ledger.
// ---------------------------------------------------------------------------------------

/// A minimum release age of a day, at site time `now`.
fn soak(fixture: &Fixture, now: u64) -> InstallPolicy {
    InstallPolicy {
        release_age: Some(ReleaseAgePolicy {
            minimum: Duration::from_secs(DAY),
            undated: UndatedRelease::SoakFromArrival,
            overrides: Default::default(),
            registry_keys: Vec::new(),
            now: Some(now),
        }),
        ..fixture.policy()
    }
}

fn slow(fixture: &Fixture, version: &str, capabilities: &[&str]) -> Vec<u8> {
    package(
        &spy("slow", version, capabilities, &["page.props"]),
        wasm("hostile"),
        Some(&fixture.key),
    )
}

/// A site gate that refuses every install.
struct Refuse;

impl corlith_plugin::InstallGate for Refuse {
    fn decide(&self, _: &corlith_plugin::InstallReview) -> corlith_plugin::InstallDecision {
        corlith_plugin::InstallDecision::Refuse
    }
}

async fn soak_until(manager: &PluginManager) -> Option<u64> {
    running(manager, "slow")
        .await
        .candidate
        .and_then(|candidate| candidate.soak_until)
}

on_both_runtimes! {
    /// The reviewer's three steps: malicious 2.0 asks for a new capability, is staged for
    /// review and rejected; weeks later a benign 1.5 with that capability is approved;
    /// then 2.0 is offered again. It must soak a full minimum age from now.
    async fn w4_a_rejected_release_does_not_keep_its_soak_clock() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        install_enabled_by(&fixture, &manager, &spy("slow", "1.0.0", &["kv"], &["page.props"]), &fixture.key, &["kv"]).await;
        let malicious = slow(&fixture, "2.0.0", &["kv", "log"]);
        let staged = manager.install(&malicious, &soak(&fixture, T0)).await.expect("installs");
        assert!(staged.staged && soak_until(&manager).await.is_none(), "{staged:?}");
        manager.reject(&id("slow")).await.expect("rejects");
        let later = T0 + 21 * DAY;
        let benign = manager.install(&slow(&fixture, "1.5.0", &["kv", "log"]), &soak(&fixture, later)).await.expect("installs");
        manager.approve(&id("slow"), &benign.version, caps(&["kv", "log"]), &benign.consent_sha256).await.expect("approves");
        let now = later + 3_600;
        let again = manager.install(&malicious, &soak(&fixture, now)).await.expect("installs");
        assert!(again.staged, "the rejected release activated at once: {again:?}");
        assert!(soak_until(&manager).await.is_some_and(|until| until >= now + DAY), "{:?}", soak_until(&manager).await);
        assert!(manager.promote_soaked(&soak(&fixture, now + DAY - 1)).await.expect("promotes").is_empty());
        assert_eq!(manager.promote_soaked(&soak(&fixture, now + DAY)).await.expect("promotes").len(), 1);
    }

    /// A candidate superseded by another, or refused by the gate, restarts its soak too.
    async fn w4_a_superseded_or_refused_release_restarts_its_soak() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        install_enabled_by(&fixture, &manager, &spy("slow", "1.0.0", &["kv"], &["page.props"]), &fixture.key, &["kv"]).await;
        let first = slow(&fixture, "1.1.0", &["kv"]);
        manager.install(&first, &soak(&fixture, T0)).await.expect("installs");
        assert_eq!(soak_until(&manager).await, Some(T0 + DAY));
        // Offered again unchanged while staged: the clock keeps running.
        manager.install(&first, &soak(&fixture, T0 + 60)).await.expect("installs again");
        assert_eq!(soak_until(&manager).await, Some(T0 + DAY));
        // Superseded by 1.2.0, which is then rejected: 1.1.0 starts afresh.
        manager.install(&slow(&fixture, "1.2.0", &["kv"]), &soak(&fixture, T0 + 120)).await.expect("installs");
        manager.reject(&id("slow")).await.expect("rejects");
        manager.install(&first, &soak(&fixture, T0 + 2 * DAY)).await.expect("installs");
        assert_eq!(soak_until(&manager).await, Some(T0 + 3 * DAY), "a superseded release kept its clock");
        manager.reject(&id("slow")).await.expect("rejects");
        // Refused by the site's gate.
        let refuse = InstallPolicy {
            gate: Some(corlith_plugin::InstallGateRef(Arc::new(Refuse))),
            ..soak(&fixture, T0 + 3 * DAY)
        };
        assert!(manager.install(&first, &refuse).await.is_err());
        manager.install(&first, &soak(&fixture, T0 + 4 * DAY)).await.expect("installs");
        assert_eq!(soak_until(&manager).await, Some(T0 + 5 * DAY), "a refused release kept its clock");
    }
}

on_both_runtimes! {
    /// The reviewer's attack: the state row's `soak_until` of a soaking candidate is moved
    /// into the past. Promotion recomputes the wait from the ledger and leaves it staged.
    async fn w5_promotion_ignores_an_edited_soak_until() {
        let mut fixture = Fixture::new();
        let manager = fixture.manager().await;
        install_enabled_by(&fixture, &manager, &spy("slow", "1.0.0", &["kv"], &["page.props"]), &fixture.key, &["kv"]).await;
        manager.install(&slow(&fixture, "1.1.0", &["kv"]), &soak(&fixture, T0)).await.expect("installs");
        assert_eq!(soak_until(&manager).await, Some(T0 + DAY));
        drop(manager);
        let path = fixture.root.path().join("plugins.json");
        let mut state: Value = serde_json::from_slice(&std::fs::read(&path).expect("reads")).expect("json");
        state["plugins"]["slow"]["staged"]["soak_until"] = json!(1);
        std::fs::write(&path, state.to_string()).expect("writes");
        fixture.restart();
        let manager = fixture.manager().await;
        let promoted = manager.promote_soaked(&soak(&fixture, T0 + 3_600)).await.expect("promotes");
        assert!(promoted.is_empty(), "an edited soak_until activated the candidate: {promoted:?}");
        assert_eq!(running(&manager, "slow").await.version, semver::Version::new(1, 0, 0));
        assert_eq!(soak_until(&manager).await, Some(T0 + DAY), "the wait is the ledger's");
    }
}

// ---------------------------------------------------------------------------------------
// W7 (plugin side): what a subtype rename lifts beyond subtype-scoped hooks.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    /// Every enabled or held plugin with a type-level restriction hook for an entity type
    /// (it may branch on the subtype name in the payload); disabled plugins and staged
    /// candidates with subtype-scoped hooks are reported for a warning, flagged as such.
    async fn w7_type_restrictors_and_inactive_subtype_bindings_are_listed() {
        let fixture = Fixture::new();
        let manager = open_keyed(&fixture, None).await.expect("opens");
        tenancy(&fixture, &manager, &fixture.other).await;
        // A plugin with only a non-restriction hook, and one never enabled.
        install_enabled_by(&fixture, &manager, &spy("p", "1.0.0", &["kv"], &["page.props"]), &fixture.key, &["kv"]).await;
        manager
            .install(&package(&spy("d", "1.0.0", &WRITE, &[ACCESS, "entity.content.secret.access"]), wasm("hostile"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("installs");
        let found = manager.type_restrictors("content").await.expect("lists");
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].id, id("t"));
        assert!(!found[0].held);
        assert_eq!(found[0].restrictions, [ACCESS, RESTRICT]);
        assert!(manager.type_restrictors("user").await.expect("lists").is_empty());
        // Held: its stubs restrict at type level too.
        manager.revoke_key(&fixture.other_public, "incident").await.expect("revokes");
        let found = manager.type_restrictors("content").await.expect("lists");
        assert!(found.len() == 1 && found[0].held, "{found:?}");

        // Subtype bindings: the disabled plugin, and a staged candidate that would subscribe.
        install_enabled_by(&fixture, &manager, &spy("s", "1.0.0", &WRITE, &[ACCESS]), &fixture.key, &WRITE).await;
        let staged = manager
            .install(&package(&spy("s", "1.1.0", &WRITE, &[ACCESS, "entity.content.secret.restrict_query"]), wasm("hostile"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("installs");
        assert!(staged.staged, "{staged:?}");
        let bindings = manager.subtype_bindings("content", "secret").await.expect("lists");
        let state = |name: &str| bindings.iter().find(|binding| binding.id == id(name)).map(|binding| binding.state);
        assert_eq!(state("d"), Some(corlith_plugin::BindingState::Disabled), "{bindings:?}");
        assert_eq!(state("s"), Some(corlith_plugin::BindingState::Staged), "{bindings:?}");
        assert_eq!(state("t"), None, "{bindings:?}");
        let s = bindings.iter().find(|binding| binding.id == id("s")).expect("s");
        assert_eq!(s.version, semver::Version::new(1, 1, 0));
        assert_eq!(s.hooks, ["entity.content.secret.restrict_query"]);
        assert_eq!(s.restrictions, ["entity.content.secret.restrict_query"]);
        // The kernel's refusal list is unchanged: neither is enabled or held.
        assert!(manager.subtype_subscribers("content", "secret").await.expect("lists").is_empty());
    }
}
