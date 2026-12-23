//! Exploit tests for the plugin-crate findings of the seventh security review
//! (`docs/security/reviews/2026-12-13-seventh-review.md`): X13 and X15, the W4 gap it names
//! (rejecting a candidate whose soak clock runs) and the W2 guards one at a time. Each test
//! performs the attack and asserts that it fails; the test names carry the finding id.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{Fixture, caps, id, package, test_limits, wasm};
use corlith_core::{Error, Result};
use corlith_plugin::hook_policy::{Effect, HookPolicy};
use corlith_plugin::{
    AdoptionDecision, InstallPolicy, InstalledPlugin, JsonFileStateStore, LedgerEntry, LedgerHead,
    LedgerKey, ManagerOptions, Package, PluginManager, PluginServices, PluginStateStore,
    ReleaseAgePolicy, RotationStatement, Runtime, TrustAnchors, UndatedRelease, entry_hash,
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

/// A manager opened as the kernel opens it: with the ledger key (if any) and the head last
/// exported outside the database (if any).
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

fn sorted(names: &[String]) -> Vec<String> {
    let mut names = names.to_vec();
    names.sort();
    names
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

fn authenticated(entries: &[LedgerEntry]) -> usize {
    entries
        .iter()
        .filter(|entry| entry.authentic(&ledger_key()))
        .count()
}

// ---------------------------------------------------------------------------------------
// X13: while an adoption waits, nothing is appended, so it stays possible.
// ---------------------------------------------------------------------------------------

/// A site whose ledger was written without a key, with a surplus entry beyond the head last
/// exported: the key is configured, so the adoption waits for the operator. Returns the head.
async fn pending_adoption(fixture: &mut Fixture) -> (LedgerHead, String) {
    let manager = open(fixture, None, None).await.expect("opens");
    tenancy(fixture, &manager, &fixture.key).await;
    let head = manager.ledger_head().await.expect("head").expect("kept");
    drop(manager);
    let forged = append_forged(
        fixture,
        json!({
            "kind": "pin", "id": "t", "key": fixture.other_public, "version": "1.0.0", "reason": "approved",
        }),
    )
    .await;
    fixture.restart();
    (head, forged)
}

on_both_runtimes! {
    /// The reviewer's scenario: while the adoption waits, a gated plugin action (a key
    /// revocation, a disable, an install attempt, a maintenance run) is taken. The adoption
    /// must still succeed afterwards, and once adopted the plugin runs again as it was, with
    /// no manual re-enable (the residual the sixth review recorded).
    async fn x13_plugin_actions_while_an_adoption_waits_do_not_make_it_impossible() {
        let mut fixture = Fixture::new();
        let (head, forged) = pending_adoption(&mut fixture).await;
        let manager = open(&fixture, Some(ledger_key()), Some(&head)).await.expect("opens");
        assert!(manager.ledger_adoption_pending(), "the adoption is pending");
        let t = listed(&manager, "t").await;
        assert!(!t.active && t.held.is_some(), "everything is held while it waits: {t:?}");

        // Gated actions meanwhile.
        let revoked = "ab".repeat(32);
        manager.revoke_key(&revoked, "incident").await.expect("a revocation is not refused");
        let fresh = manager
            .install(&package(&spy("n", "1.0.0", &["kv"], &[]), wasm("hostile"), Some(&fixture.key)), &fixture.policy())
            .await;
        assert!(
            matches!(&fresh, Err(Error::Conflict(message)) if message.contains("adopted")),
            "an install records publisher facts: refused while the adoption waits: {fresh:?}"
        );
        let soak = InstallPolicy {
            release_age: Some(ReleaseAgePolicy {
                minimum: Duration::from_secs(DAY),
                undated: UndatedRelease::SoakFromArrival,
                overrides: Default::default(),
                registry_keys: Vec::new(),
                now: Some(T0),
            }),
            ..fixture.policy()
        };
        assert!(manager.promote_soaked(&soak).await.expect("maintains").is_empty());
        let entries = store(&fixture).ledger().await.expect("reads").expect("kept");
        assert_eq!(authenticated(&entries), 0, "X13: an authenticated entry was appended while the adoption waited");
        drop(manager);

        // A second open while it waits appends nothing either.
        fixture.restart();
        drop(open(&fixture, Some(ledger_key()), Some(&head)).await.expect("opens"));
        let entries = store(&fixture).ledger().await.expect("reads").expect("kept");
        assert_eq!(authenticated(&entries), 0, "X13: the open appended an authenticated entry");

        // The operator decides; the adoption succeeds.
        assert!(corlith_plugin::ledger_adoption_needed(&store(&fixture), &ledger_key()).await.expect("checks"));
        let decision = AdoptionDecision { accept: Vec::new(), reject: vec![forged] };
        corlith_plugin::adopt_ledger_key_decided(&store(&fixture), &ledger_key(), Some(&head), &decision)
            .await
            .expect("X13: the adoption was refused after plugin actions while it waited");

        // Once adopted, the plugin runs as it was, and the revocation reaches the ledger.
        fixture.restart();
        let manager = open(&fixture, Some(ledger_key()), None).await.expect("opens");
        assert!(!manager.ledger_adoption_pending());
        let t = listed(&manager, "t").await;
        assert!(t.active && t.held.is_none(), "the plugin needs a manual re-enable after the adoption: {t:?}");
        assert!(manager.revoked_keys().await.contains_key(&revoked));
        let entries = store(&fixture).ledger().await.expect("reads").expect("kept");
        assert!(
            entries.iter().any(|entry| matches!(entry, LedgerEntry::Revocation { key, .. } if *key == revoked) && entry.authentic(&ledger_key())),
            "the revocation taken while the adoption waited was not appended after it"
        );
    }

    /// Disabling while the adoption waits records no publisher fact: it is allowed, and the
    /// adoption still succeeds; the plugin stays disabled afterwards, as decided.
    async fn x13_a_disable_while_an_adoption_waits_is_kept_and_adoption_succeeds() {
        let mut fixture = Fixture::new();
        let (head, forged) = pending_adoption(&mut fixture).await;
        let manager = open(&fixture, Some(ledger_key()), Some(&head)).await.expect("opens");
        manager.disable(&id("t")).await.expect("disables");
        drop(manager);
        let decision = AdoptionDecision { accept: Vec::new(), reject: vec![forged] };
        corlith_plugin::adopt_ledger_key_decided(&store(&fixture), &ledger_key(), Some(&head), &decision)
            .await
            .expect("X13: the adoption was refused after a disable while it waited");
        fixture.restart();
        let manager = open(&fixture, Some(ledger_key()), None).await.expect("opens");
        let t = listed(&manager, "t").await;
        assert!(!t.active && t.held.is_none(), "{t:?}");
        assert_eq!(t.status, corlith_plugin::PluginStatus::Disabled);
    }
}

// ---------------------------------------------------------------------------------------
// X15: what enabling (or approving) removes is measured against what was last enforced,
// whatever retention dropped since.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    /// The reviewer's attack: `t` 1.0 restricts and runs; an administrator disables it. While
    /// it is disabled, three newer versions without those restrictions are installed (a
    /// disabled plugin's upgrades do not stage), so retention drops 1.0. Enabling must still
    /// list what 1.0 enforced, and so must the confirmation an uninstall needs.
    async fn x15_retention_does_not_drop_what_enabling_removes() {
        let fixture = Fixture::new();
        let manager = open(&fixture, None, None).await.expect("opens");
        tenancy(&fixture, &manager, &fixture.key).await;
        manager.disable(&id("t")).await.expect("disables");
        for version in ["1.1.0", "1.2.0", "1.3.0"] {
            let upgrade = manager
                .install(&package(&spy("t", version, &WRITE, &[]), wasm("hostile"), Some(&fixture.key)), &fixture.policy())
                .await
                .expect("installs");
            assert!(!upgrade.staged, "a disabled plugin's upgrade does not stage: {upgrade:?}");
        }
        let versions: Vec<String> = manager.versions(&id("t")).await.expect("versions").iter().map(|v| v.version.to_string()).collect();
        assert!(!versions.contains(&"1.0.0".to_owned()), "retention dropped 1.0: {versions:?}");
        let review = manager.review(&id("t")).await.expect("reviews");
        assert_eq!(
            sorted(&review.removed_restrictions),
            [ACCESS, RESTRICT],
            "X15: enabling lists nothing removed once retention dropped the enforced version"
        );
        let confirmation = manager.disable_confirmation(&id("t")).await.expect("confirmation");
        assert_eq!(sorted(&confirmation.restrictions), [ACCESS, RESTRICT], "uninstalling removes them for good");
        // Once an administrator enables it, acknowledging that, the list is what runs.
        manager.enable(&id("t"), caps(&WRITE)).await.expect("enables");
        assert!(manager.review(&id("t")).await.expect("reviews").removed_restrictions.is_empty());
    }

    /// The same sink through approval: a disabled plugin's upgrade that requests a new
    /// capability is staged; approving it runs it, so its review lists what the plugin last
    /// enforced and the candidate lacks.
    async fn x15_approving_a_candidate_of_a_disabled_plugin_lists_what_it_last_enforced() {
        let fixture = Fixture::new();
        let manager = open(&fixture, None, None).await.expect("opens");
        tenancy(&fixture, &manager, &fixture.key).await;
        manager.disable(&id("t")).await.expect("disables");
        let more: Vec<&str> = WRITE.iter().copied().chain(["log"]).collect();
        let staged = manager
            .install(&package(&spy("t", "1.1.0", &more, &[]), wasm("hostile"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("installs");
        assert!(staged.staged, "{staged:?}");
        let review = manager.review_candidate(&id("t")).await.expect("reviews");
        assert_eq!(
            sorted(&review.removed_restrictions),
            [ACCESS, RESTRICT],
            "X15: approving a disabled plugin's candidate lists nothing removed"
        );
        let summary = listed(&manager, "t").await.candidate.expect("a candidate");
        assert_eq!(summary.removed_restrictions, review.removed_restrictions, "the listing shows the same");
    }
}

// ---------------------------------------------------------------------------------------
// W4 gap: rejecting a candidate whose soak clock runs resets the clock.
// ---------------------------------------------------------------------------------------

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

fn slow(fixture: &Fixture, version: &str) -> Vec<u8> {
    package(
        &spy("slow", version, &["kv"], &["page.props"]),
        wasm("hostile"),
        Some(&fixture.key),
    )
}

async fn soak_until(manager: &PluginManager) -> Option<u64> {
    listed(manager, "slow")
        .await
        .candidate
        .and_then(|candidate| candidate.soak_until)
}

on_both_runtimes! {
    /// A candidate soaks (its clock runs, nothing to review), an administrator rejects it, and
    /// it is offered again two days later: it must soak a full minimum age from then, not
    /// activate at once on the clock its rejected staging started.
    async fn w4_rejecting_a_soaking_candidate_resets_its_clock() {
        let fixture = Fixture::new();
        let manager = open(&fixture, None, None).await.expect("opens");
        install_enabled_by(&fixture, &manager, &spy("slow", "1.0.0", &["kv"], &["page.props"]), &fixture.key, &["kv"]).await;
        let release = slow(&fixture, "1.1.0");
        manager.install(&release, &soak(&fixture, T0)).await.expect("installs");
        assert_eq!(soak_until(&manager).await, Some(T0 + DAY), "it soaks");
        manager.reject(&id("slow")).await.expect("rejects");
        let later = T0 + 2 * DAY;
        let again = manager.install(&release, &soak(&fixture, later)).await.expect("installs");
        assert!(again.staged, "W4: a rejected soaking release activated on its old clock: {again:?}");
        assert_eq!(soak_until(&manager).await, Some(later + DAY));
    }
}

// ---------------------------------------------------------------------------------------
// W2: each of the two guards, alone.
// ---------------------------------------------------------------------------------------

/// `t` signed by the fixture's key K1, then a rotation to K2 (both pinned in turn).
async fn rotated(fixture: &Fixture, manager: &PluginManager) {
    tenancy(fixture, manager, &fixture.key).await;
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

/// After tampering, `t` is held and a K1-signed release still stages as a publisher change.
async fn k1_is_not_pinned_again(fixture: &Fixture, manager: &PluginManager, what: &str) {
    let t = listed(manager, "t").await;
    assert!(
        !t.active && t.held.is_some(),
        "{what} was not reported as tampering: {t:?}"
    );
    let old_key = manager
        .install(
            &package(
                &spy("t", "1.2.0", &WRITE, &[RESTRICT, ACCESS]),
                wasm("hostile"),
                Some(&fixture.key),
            ),
            &fixture.policy(),
        )
        .await
        .expect("installs");
    assert!(
        old_key.staged && old_key.publisher_change.is_some(),
        "{what} re-pinned K1: {old_key:?}"
    );
}

on_both_runtimes! {
    /// The duplicate guard alone: in a ledger from before positions were recorded, the
    /// earlier chaining rule accepts an entry naming *any* earlier entry, so a byte-identical
    /// copy of the old K1 pin appended at the end is well chained. Only the duplicate check
    /// refuses it.
    async fn w2_the_copy_guard_alone_refuses_a_replayed_legacy_pin() {
        let mut fixture = Fixture::new();
        let manager = open(&fixture, None, None).await.expect("opens");
        rotated(&fixture, &manager).await;
        drop(manager);
        // The ledger as the previous release chained it (no positions), then the copy.
        let path = store(&fixture).ledger_path();
        let mut lines = Vec::new();
        let mut tip = corlith_plugin::LEDGER_GENESIS.to_owned();
        let mut k1_pin = None;
        for entry in store(&fixture).ledger().await.expect("reads").expect("kept") {
            let mut value = serde_json::to_value(&entry).expect("json");
            let object = value.as_object_mut().expect("object");
            object.remove("seq");
            object.insert("prev".into(), json!(tip));
            let legacy: LedgerEntry = serde_json::from_value(value).expect("entry");
            tip = entry_hash(&legacy);
            let line = serde_json::to_string(&legacy).expect("json");
            if matches!(&legacy, LedgerEntry::Pin { key: Some(key), .. } if *key == fixture.public_key) {
                k1_pin = Some(line.clone());
            }
            lines.push(line);
        }
        lines.push(k1_pin.expect("the K1 pin"));
        std::fs::write(&path, format!("{}\n", lines.join("\n"))).expect("writes");
        let entries = store(&fixture).ledger().await.expect("reads").expect("kept");
        let refused = corlith_plugin::verify_ledger(&entries, None);
        assert!(
            matches!(&refused, Err(problem) if problem.contains("copy")),
            "the copy guard did not report the replayed entry: {refused:?}"
        );
        fixture.restart();
        let manager = open(&fixture, None, None).await.expect("opens");
        k1_is_not_pinned_again(&fixture, &manager, "a replayed legacy pin").await;
    }

    /// The position guard alone: no entry is copied, but the K2 rotation pin is removed from
    /// the middle of an authenticated ledger (a store that lost or had a row deleted). Every
    /// remaining entry is authentic and unique; only the position and predecessor check sees
    /// the gap and reports the ledger as tampered with (the entries from the gap on are not
    /// replayed). The plugin is held for review for that reason.
    async fn w2_the_position_guard_alone_refuses_a_removed_rotation() {
        let mut fixture = Fixture::new();
        let manager = open(&fixture, Some(ledger_key()), None).await.expect("opens");
        rotated(&fixture, &manager).await;
        // A later entry, so the removed row is in the middle.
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
        let entries = store(&fixture).ledger().await.expect("reads").expect("kept");
        let mut copies = std::collections::BTreeSet::new();
        assert!(entries.iter().all(|entry| copies.insert(entry_hash(entry))), "no entry is a copy");
        assert!(entries.iter().all(|entry| entry.authentic(&ledger_key())), "every entry is authentic");
        let refused = corlith_plugin::verify_ledger(&entries, None);
        assert!(
            matches!(&refused, Err(problem) if problem.contains("position")),
            "the position guard did not report the gap: {refused:?}"
        );
        fixture.restart();
        let manager = open(&fixture, Some(ledger_key()), None).await.expect("opens");
        let t = listed(&manager, "t").await;
        assert!(!t.active, "{t:?}");
        assert!(
            t.held.as_deref().is_some_and(|why| why.contains("was tampered with")),
            "a removed rotation pin was not reported as a broken chain: {t:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------
// W7 remainder: structure changes made while a plugin does not run are acknowledged when it
// runs again.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    /// A subtype is renamed while a disabled tenancy plugin (type-level restriction hooks), a
    /// never-enabled plugin bound to the subtype by name, and a staged candidate that would
    /// add a type-level hook are installed: each is noted, and enabling or approving it lists
    /// the change among what it removes; running it clears the note. A plugin that does not
    /// restrict the type is not noted, and one in force is the kernel's to refuse for.
    async fn w7_structure_changes_while_not_running_are_acknowledged_when_it_runs() {
        let fixture = Fixture::new();
        let manager = open(&fixture, None, None).await.expect("opens");
        tenancy(&fixture, &manager, &fixture.key).await;
        manager.disable(&id("t")).await.expect("disables");
        manager
            .install(&package(&spy("s", "1.0.0", &WRITE, &["entity.content.secret.access"]), wasm("hostile"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("installs");
        install_enabled_by(&fixture, &manager, &spy("u", "1.0.0", &WRITE, &[]), &fixture.key, &WRITE).await;
        let staged = manager
            .install(&package(&spy("u", "1.1.0", &WRITE, &[ACCESS]), wasm("hostile"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("installs");
        assert!(staged.staged, "{staged:?}");
        install_enabled_by(&fixture, &manager, &spy("e", "1.0.0", &WRITE, &[ACCESS]), &fixture.key, &WRITE).await;
        install_enabled_by(&fixture, &manager, &spy("p", "1.0.0", &["kv"], &["page.props"]), &fixture.key, &["kv"]).await;

        let change = "the subtype `content.secret` was renamed to `content.open`";
        let noted = manager.note_structure_change("content", "secret", change).await.expect("notes");
        let ids: Vec<String> = noted.iter().map(|binding| binding.id.to_string()).collect();
        assert_eq!(ids, ["s", "t", "u"], "{noted:?}");
        let state = |name: &str| noted.iter().find(|binding| binding.id == id(name)).map(|binding| binding.state);
        assert_eq!(state("u"), Some(corlith_plugin::BindingState::Staged));
        assert_eq!(state("t"), Some(corlith_plugin::BindingState::Disabled));
        // Another subtype's change concerns only the type-level hooks.
        let other = manager.note_structure_change("content", "page", "the subtype `content.page` was deleted").await.expect("notes");
        let ids: Vec<String> = other.iter().map(|binding| binding.id.to_string()).collect();
        assert_eq!(ids, ["t", "u"], "{other:?}");

        let review = manager.review(&id("t")).await.expect("reviews");
        assert!(review.removed_restrictions.iter().any(|item| item.starts_with(change)), "W7: enabling does not show the change: {review:?}");
        let candidate = manager.review_candidate(&id("u")).await.expect("reviews");
        assert!(candidate.removed_restrictions.iter().any(|item| item.starts_with(change)), "W7: approving does not show the change: {candidate:?}");
        assert!(manager.review(&id("s")).await.expect("reviews").removed_restrictions.iter().any(|item| item.starts_with(change)));
        assert!(manager.structure_notes(&id("e")).await.expect("notes").is_empty(), "in force: not noted");
        assert!(manager.structure_notes(&id("p")).await.expect("notes").is_empty(), "unrelated: not noted");

        // Running it again is the acknowledgement; the notes go.
        manager.enable(&id("t"), caps(&WRITE)).await.expect("enables");
        assert!(manager.structure_notes(&id("t")).await.expect("notes").is_empty());
        let candidate = manager.review_candidate(&id("u")).await.expect("reviews");
        manager.approve(&id("u"), &candidate.version, caps(&WRITE), &candidate.consent_sha256).await.expect("approves");
        assert!(manager.structure_notes(&id("u")).await.expect("notes").is_empty());
    }
}

// ---------------------------------------------------------------------------------------
// Release review of the page Plugins, LK1: a ledger key exchanged for another.
// ---------------------------------------------------------------------------------------

/// Somebody who can write to the database plants a publisher; the operator rejects the entry when
/// the first key is adopted. Later the key is exchanged (its file is lost, say) and the start
/// adopts the new one without asking, as the exported head fits. What was rejected stays so.
#[tokio::test]
async fn lk1_an_exchanged_key_does_not_trust_what_was_rejected() {
    let mut fixture = Fixture::new();
    let (head, forged) = pending_adoption(&mut fixture).await;
    let decision = AdoptionDecision {
        accept: Vec::new(),
        reject: vec![forged],
    };
    let store = store(&fixture);
    corlith_plugin::adopt_ledger_key_decided(&store, &ledger_key(), Some(&head), &decision)
        .await
        .expect("adopted");
    fixture.restart();
    let manager = open(&fixture, Some(ledger_key()), None)
        .await
        .expect("opens");
    let head = manager.ledger_head().await.expect("head").expect("kept");
    drop(manager);

    let other = LedgerKey::new([9u8; 32]).expect("key");
    // What the kernel does at the start; to refuse it, and so ask, is as good.
    if corlith_plugin::adopt_ledger_key(&store, &other, Some(&head))
        .await
        .is_err()
    {
        return;
    }
    fixture.restart();
    let manager = open(&fixture, Some(other), None).await.expect("opens");
    let planted = package(
        &spy("t", "1.1.0", &WRITE, &[RESTRICT, ACCESS]),
        wasm("hostile"),
        Some(&fixture.other),
    );
    let upgrade = manager
        .install(&planted, &fixture.policy())
        .await
        .expect("installs or waits");
    assert!(
        upgrade.staged,
        "an upgrade by the planted publisher runs at once: {upgrade:?}"
    );
}

/// The operator is asked about every entry when the key is exchanged, and cannot accept by
/// mistake what was rejected under the first key.
#[tokio::test]
async fn an_exchanged_key_asks_about_every_entry_and_keeps_rejections() {
    let mut fixture = Fixture::new();
    let (head, forged) = pending_adoption(&mut fixture).await;
    let decision = AdoptionDecision {
        accept: Vec::new(),
        reject: vec![forged.clone()],
    };
    let store = store(&fixture);
    corlith_plugin::adopt_ledger_key_decided(&store, &ledger_key(), Some(&head), &decision)
        .await
        .expect("adopted");
    fixture.restart();
    let manager = open(&fixture, Some(ledger_key()), None)
        .await
        .expect("opens");
    let head = manager.ledger_head().await.expect("head").expect("kept");
    drop(manager);

    let other = LedgerKey::new([9u8; 32]).expect("key");
    let surplus = corlith_plugin::ledger_adoption_surplus(&store, Some(&head))
        .await
        .expect("lists");
    assert_eq!(
        surplus.len() as u64,
        head.entries,
        "every entry is asked about"
    );
    let all = || surplus.iter().map(|entry| entry.entry_sha256.clone());
    let every = AdoptionDecision {
        accept: all().collect(),
        reject: Vec::new(),
    };
    let refused =
        corlith_plugin::adopt_ledger_key_decided(&store, &other, Some(&head), &every).await;
    let error = refused.expect_err("one was rejected").to_string();
    assert!(error.contains("stays rejected"), "{error}");
    let decided = AdoptionDecision {
        accept: all().filter(|hash| *hash != forged).collect(),
        reject: vec![forged.clone()],
    };
    let adopted = corlith_plugin::adopt_ledger_key_decided(&store, &other, Some(&head), &decided)
        .await
        .expect("decided");
    assert_eq!(adopted.rejected, [forged]);
    fixture.restart();
    let manager = open(&fixture, Some(other), None).await.expect("opens");
    assert!(!manager.ledger_adoption_pending());
    assert_eq!(manager.ledger_problem(), None);
}
