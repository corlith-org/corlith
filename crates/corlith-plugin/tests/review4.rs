//! Exploit tests for the plugin-crate findings of the fourth security review
//! (`docs/security/reviews/2026-12-11-fourth-review.md`): F1, F5 (plugin side), F6, F7,
//! the weak start probe, staged rollout (minimum release age) and F10g. Each test performs
//! the attack the review describes (and its variants on the other paths to the same sink)
//! and asserts that it fails; the test names carry the finding id.

mod common;

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use common::{Fixture, caps, id, package, test_limits, wasm};
use corlith_core::hooks::HookOutcome;
use corlith_core::{Error, Identifier, Result};
use corlith_plugin::capability::HostName;
use corlith_plugin::hook_policy::{Effect, HookPolicy};
use corlith_plugin::testing::MemoryHost;
use corlith_plugin::{
    Host, InstallDecision, InstallGate, InstallGateRef, InstallPolicy, InstallReview,
    InstalledPlugin, JsonFileStateStore, Limits, LogLevel, ManagerOptions, ManualClock,
    OutboundRequest, OutboundResponse, PluginManager, PluginServices, PluginStateStore,
    RecoveryDecision, ReleaseAgePolicy, ReleaseAttestation, Runtime, TrustAnchors, UndatedRelease,
    verify_ledger,
};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};

// ---------------------------------------------------------------------------------------
// Shared helpers.
// ---------------------------------------------------------------------------------------

const RESTRICT: &str = "entity.content.restrict_query";
const ACCESS: &str = "entity.content.access";
const WRITE: [&str; 4] = ["log", "kv", "entity:read:content", "entity:write:content"];
const READ_ONLY: [&str; 2] = ["kv", "entity:read:content"];

/// A manifest running `component`'s behaviour under `id` with capabilities and hooks
/// (`api` 0.3 unless the legacy component is meant).
fn spy(id: &str, version: &str, capabilities: &[&str], hooks: &[&str]) -> String {
    manifest_for(id, version, "0.3", capabilities, hooks, "")
}

fn manifest_for(
    id: &str,
    version: &str,
    api: &str,
    capabilities: &[&str],
    hooks: &[&str],
    extra: &str,
) -> String {
    let list = capabilities
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let mut text = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"{version}\"\napi_version = \"{api}\"\n\
         capabilities = [{list}]\n{extra}"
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

/// Whether the restriction still applies with authority: a full delivery to the hostile
/// spy answers with `spied`, a denial is an error. An empty outcome list, or the unchanged
/// payload of a read-only delivery, is the fail-open state.
fn enforced(outcomes: &[HookOutcome]) -> bool {
    outcomes.iter().any(|outcome| match &outcome.result {
        Err(_) => true,
        Ok(reply) => reply.get("spied") == Some(&Value::Bool(true)),
    })
}

fn denied(outcomes: &[HookOutcome]) -> bool {
    !outcomes.is_empty() && outcomes.iter().all(|outcome| outcome.result.is_err())
}

fn listed(list: &[InstalledPlugin], name: &str) -> InstalledPlugin {
    list.iter()
        .find(|plugin| plugin.id == id(name))
        .unwrap_or_else(|| panic!("{name} is listed"))
        .clone()
}

async fn running(manager: &PluginManager, name: &str) -> InstalledPlugin {
    listed(&manager.list().await.expect("lists"), name)
}

/// The site's hook policy with the kernel's `access` event classified (before the
/// manager boots, as the kernel does).
fn access_policy() -> Arc<HookPolicy> {
    let policy = Arc::new(HookPolicy::new());
    policy.register_entity_event("access", Effect::Collect);
    policy
}

fn services(fixture: &Fixture) -> PluginServices {
    PluginServices {
        runtime: Runtime::shared().expect("runtime"),
        host: fixture.host.clone(),
        hooks: fixture.hooks.clone(),
        permissions: fixture.permissions.clone(),
        state: Arc::new(JsonFileStateStore::new(
            fixture.root.path().join("plugins.json"),
        )),
    }
}

async fn manager_with_access(fixture: &Fixture) -> PluginManager {
    PluginManager::open_with_hook_policy(
        &fixture.settings(),
        test_limits(),
        services(fixture),
        access_policy(),
    )
    .await
    .expect("manager opens")
}

/// Install (signed by `key`) and enable with everything requested.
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

/// Stages upgrades of security-critical plugins (the default `install_gate` setting).
struct StageCritical;

impl InstallGate for StageCritical {
    fn decide(&self, review: &InstallReview) -> InstallDecision {
        if review.upgrade && review.security_critical {
            InstallDecision::Stage
        } else {
            InstallDecision::Auto
        }
    }
}

/// Records what the gate was asked.
#[derive(Default)]
struct Recording(std::sync::Mutex<Vec<InstallReview>>);

impl InstallGate for Recording {
    fn decide(&self, review: &InstallReview) -> InstallDecision {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(review.clone());
        InstallDecision::Auto
    }
}

/// Every install-gate mode the settings offer that would auto-activate a routine upgrade.
fn gate_modes(fixture: &Fixture) -> Vec<(&'static str, InstallPolicy)> {
    vec![
        ("auto", fixture.policy()),
        (
            "stage_security_critical",
            InstallPolicy {
                gate: Some(InstallGateRef(Arc::new(StageCritical))),
                ..fixture.policy()
            },
        ),
    ]
}

/// The tenancy plugin `t` 1.0: restricts listings and access to `content` with write
/// authority, signed by `key`.
async fn tenancy(fixture: &Fixture, manager: &PluginManager, key: &SigningKey) {
    install_enabled_by(
        fixture,
        manager,
        &spy("t", "1.0.0", &WRITE, &[RESTRICT, ACCESS]),
        wasm("hostile"),
        key,
        &WRITE,
    )
    .await;
    assert!(enforced(&listing(fixture).await) && enforced(&access(fixture).await));
}

/// Install `text` as an upgrade of `t` under `policy` and assert it was staged for review
/// beside the running 1.0, whose restrictions still apply with authority.
async fn assert_staged(
    fixture: &Fixture,
    manager: &PluginManager,
    text: &str,
    policy: &InstallPolicy,
    removed: &[&str],
    case: &str,
) -> InstalledPlugin {
    let upgrade = manager
        .install(&package(text, wasm("hostile"), Some(&fixture.key)), policy)
        .await
        .expect("installs");
    assert!(
        upgrade.staged,
        "{case}: an upgrade that weakens the restrictions auto-activated: {upgrade:?}"
    );
    for hook in removed {
        assert!(
            upgrade
                .review_reasons
                .iter()
                .any(|reason| reason.contains("restriction") && reason.contains(hook)),
            "{case}: the review does not name the removed restriction `{hook}`: {:?}",
            upgrade.review_reasons
        );
    }
    let t = running(manager, "t").await;
    assert!(
        t.active && t.version == semver::Version::new(1, 0, 0),
        "{case}: {t:?}"
    );
    assert!(
        enforced(&listing(fixture).await),
        "{case}: listings lost their restriction"
    );
    assert!(
        enforced(&access(fixture).await),
        "{case}: anonymous access lost its restriction"
    );
    upgrade
}

// ---------------------------------------------------------------------------------------
// F1: the restriction set never shrinks without review.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    /// The reviewer's first variant: `t` 1.1 from the pinned key drops the restriction
    /// hooks. Staged in every gate mode, with the removed restrictions named.
    async fn f1_dropping_restriction_hooks_is_staged_in_every_gate_mode() {
        let probe = Fixture::new();
        for (mode, _) in gate_modes(&probe) {
            let fixture = Fixture::new();
            let manager = manager_with_access(&fixture).await;
            tenancy(&fixture, &manager, &fixture.key).await;
            let policy = gate_modes(&fixture)
                .into_iter()
                .find(|(name, _)| *name == mode)
                .map(|(_, policy)| policy)
                .expect("mode");
            assert_staged(&fixture, &manager, &spy("t", "1.1.0", &WRITE, &[]), &policy, &[RESTRICT, ACCESS], mode).await;
        }
    }

    /// The second variant: 1.1 keeps the hooks but drops `entity:write:content`, so they
    /// become observe-only.
    async fn f1_dropping_the_write_capability_is_staged() {
        for (mode, policy) in gate_modes(&Fixture::new()) {
            let fixture = Fixture::new();
            let manager = manager_with_access(&fixture).await;
            tenancy(&fixture, &manager, &fixture.key).await;
            let policy = InstallPolicy { trusted_keys: fixture.policy().trusted_keys, ..policy };
            assert_staged(&fixture, &manager, &spy("t", "1.1.0", &READ_ONLY, &[RESTRICT, ACCESS]), &policy, &[RESTRICT, ACCESS], mode).await;
        }
    }

    /// A narrower scope: the type-wide listing restriction becomes one subtype's.
    async fn f1_narrowing_a_restrictions_scope_is_staged() {
        let fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        tenancy(&fixture, &manager, &fixture.key).await;
        let narrowed = spy("t", "1.1.0", &WRITE, &["entity.content.article.restrict_query", ACCESS]);
        assert_staged(&fixture, &manager, &narrowed, &fixture.policy(), &[RESTRICT], "narrowed").await;
    }

    /// A plugin that declares itself security-critical drops the declaration: the
    /// upgrade is critical if the old *or* the new version is, and dropping the
    /// declaration is itself a reason for review.
    async fn f1_dropping_security_critical_is_staged_and_the_gate_sees_it_critical() {
        let fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        let declared = manifest_for("t", "1.0.0", "0.3", &["kv"], &["page.props"], "security_critical = true\n");
        install_enabled_by(&fixture, &manager, &declared, wasm("hostile"), &fixture.key, &["kv"]).await;
        let recording = Arc::new(Recording::default());
        let policy = InstallPolicy {
            gate: Some(InstallGateRef(recording.clone())),
            ..fixture.policy()
        };
        let upgrade = manager
            .install(&package(&spy("t", "1.1.0", &["kv"], &["page.props"]), wasm("hostile"), Some(&fixture.key)), &policy)
            .await
            .expect("installs");
        let seen = recording.0.lock().expect("lock").clone();
        assert!(seen.iter().all(|review| review.security_critical), "the gate was told the upgrade is not critical: {seen:?}");
        assert!(upgrade.staged, "dropping `security_critical` auto-activated: {upgrade:?}");
        assert!(upgrade.review_reasons.iter().any(|reason| reason.contains("security-critical")), "{upgrade:?}");
    }

    /// Rollback and activate are version changes too: returning to a version that
    /// restricted less is staged for review.
    async fn f1_rollback_never_drops_restrictions_silently() {
        let fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        install_enabled_by(&fixture, &manager, &spy("t", "1.0.0", &WRITE, &[]), wasm("hostile"), &fixture.key, &WRITE).await;
        let restricting = manager
            .install(&package(&spy("t", "1.1.0", &WRITE, &[RESTRICT]), wasm("hostile"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("installs");
        assert!(restricting.staged, "a new restriction hook is reviewed");
        manager
            .approve(&id("t"), &restricting.version, caps(&WRITE), &restricting.consent_sha256)
            .await
            .expect("approves");
        assert!(enforced(&listing(&fixture).await));
        for attempt in ["rollback", "activate"] {
            let outcome = match attempt {
                "rollback" => manager.rollback(&id("t")).await,
                _ => manager.activate(&id("t"), &semver::Version::new(1, 0, 0)).await,
            }
            .expect("answers");
            assert!(outcome.staged, "{attempt}: dropped the restriction without review: {outcome:?}");
            assert!(outcome.review_reasons.iter().any(|reason| reason.contains(RESTRICT)), "{outcome:?}");
            assert!(enforced(&listing(&fixture).await), "{attempt}: listings lost their restriction");
            manager.reject(&id("t")).await.expect("rejects");
        }
    }
}

// ---------------------------------------------------------------------------------------
// F7: revocation never strands a site without its restrictions.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    /// The knock-on of F1: an upgrade from the (later compromised) key drops the
    /// restrictions — reviewed and approved now, auto-activated before — and the key is
    /// then revoked. The held plugin keeps denying what its recent versions restricted.
    async fn f7_a_revoked_publisher_keeps_denying_what_its_versions_restricted() {
        let fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        tenancy(&fixture, &manager, &fixture.other).await;
        let upgrade = manager
            .install(&package(&spy("t", "1.1.0", &WRITE, &[]), wasm("hostile"), Some(&fixture.other)), &fixture.policy())
            .await
            .expect("installs");
        if upgrade.staged {
            manager
                .approve(&id("t"), &upgrade.version, caps(&WRITE), &upgrade.consent_sha256)
                .await
                .expect("an administrator approves the malicious upgrade");
        }
        assert_eq!(running(&manager, "t").await.version, semver::Version::new(1, 1, 0));
        manager.revoke_key(&fixture.other_public, "key compromised").await.expect("revokes");
        let t = running(&manager, "t").await;
        assert!(!t.active && t.held.is_some(), "{t:?}");
        let outcomes = listing(&fixture).await;
        assert!(denied(&outcomes), "the revoked plugin's stubs restrict nothing: {outcomes:?}");
        assert!(denied(&access(&fixture).await));
    }
}

// ---------------------------------------------------------------------------------------
// F5: a failed call never yields a cached allow.
// ---------------------------------------------------------------------------------------

/// A host whose `log` takes `cost` of injected time, charged like the guest's own.
struct ClockedHost {
    inner: Arc<MemoryHost>,
    clock: Arc<ManualClock>,
    cost: Duration,
}

#[async_trait]
impl Host for ClockedHost {
    async fn log(&self, plugin: &Identifier, level: LogLevel, message: &str) {
        self.clock.advance(self.cost);
        self.inner.log(plugin, level, message).await;
    }
    async fn kv_get(&self, plugin: &Identifier, key: &str) -> Result<Option<String>> {
        self.inner.kv_get(plugin, key).await
    }
    async fn kv_set(&self, plugin: &Identifier, key: &str, value: &str) -> Result<()> {
        self.inner.kv_set(plugin, key, value).await
    }
    async fn kv_delete(&self, plugin: &Identifier, key: &str) -> Result<()> {
        self.inner.kv_delete(plugin, key).await
    }
    async fn kv_list(
        &self,
        plugin: &Identifier,
        prefix: &str,
        limit: usize,
    ) -> Result<Vec<String>> {
        self.inner.kv_list(plugin, prefix, limit).await
    }
    async fn entity_get(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
    ) -> Result<Option<Value>> {
        self.inner.entity_get(plugin, entity_type, id).await
    }
    async fn entity_query(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        query: Value,
    ) -> Result<Value> {
        self.inner.entity_query(plugin, entity_type, query).await
    }
    async fn entity_save(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        entity: Value,
    ) -> Result<Value> {
        self.inner.entity_save(plugin, entity_type, entity).await
    }
    async fn entity_delete(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
    ) -> Result<()> {
        self.inner.entity_delete(plugin, entity_type, id).await
    }
    async fn config_get(&self, plugin: &Identifier, key: &str) -> Result<Option<Value>> {
        self.inner.config_get(plugin, key).await
    }
    async fn resolve(&self, host: &HostName) -> Result<Vec<IpAddr>> {
        self.inner.resolve(host).await
    }
    async fn http_fetch(
        &self,
        plugin: &Identifier,
        request: OutboundRequest,
    ) -> Result<OutboundResponse> {
        self.inner.http_fetch(plugin, request).await
    }
}

async fn clocked_manager(
    fixture: &Fixture,
    clock: &Arc<ManualClock>,
    cost: Duration,
    limits: Limits,
) -> PluginManager {
    let services = PluginServices {
        runtime: Runtime::shared().expect("runtime"),
        host: Arc::new(ClockedHost {
            inner: fixture.host.clone(),
            clock: clock.clone(),
            cost,
        }),
        hooks: fixture.hooks.clone(),
        permissions: fixture.permissions.clone(),
        state: Arc::new(JsonFileStateStore::new(
            fixture.root.path().join("plugins.json"),
        )),
    };
    let manager = PluginManager::open_with_options(
        &fixture.settings(),
        services,
        ManagerOptions {
            limits: Some(limits),
            hook_policy: None,
            clock: Some(clock.clone()),
            ..ManagerOptions::default()
        },
    )
    .await
    .expect("manager opens");
    manager
        .hook_policy()
        .register_entity_event("access", Effect::Collect);
    manager
}

on_both_runtimes! {
    /// The reviewer's attack: an allow is cached; the user then exhausts their own
    /// partition's budget so the plugin call fails, and keeps receiving the stale allow.
    async fn f5_a_failed_call_never_serves_a_cached_allow() {
        let fixture = Fixture::new();
        let clock = Arc::new(ManualClock::new());
        let limits = Limits {
            call_budget: Duration::from_secs(1),
            call_budget_interval: Duration::from_secs(3_600),
            ..test_limits()
        };
        let manager = clocked_manager(&fixture, &clock, Duration::from_secs(2), limits).await;
        install_enabled_by(&fixture, &manager, &spy("t", "1.0.0", &WRITE, &[ACCESS]), wasm("hostile"), &fixture.key, &WRITE).await;
        let first = access(&fixture).await;
        assert!(first.iter().all(|outcome| outcome.result.is_ok()), "the plugin allows: {first:?}");
        // Past the fresh TTL, within the stale one; the anonymous budget is spent.
        clock.advance(Duration::from_secs(6));
        let failed = access(&fixture).await;
        assert!(denied(&failed), "a failed call answered with a cached allow: {failed:?}");
    }
}

// ---------------------------------------------------------------------------------------
// F6: the ledger cannot be overridden through the state row.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    /// A pin injected into the mutable state row (an UPDATE with the app's credentials)
    /// must never be migrated into the ledger: a package from the injected key is still a
    /// publisher change.
    async fn f6_a_pin_injected_into_the_state_row_never_becomes_permanent() {
        let mut fixture = Fixture::new();
        let manager = fixture.manager().await;
        install_enabled_by(&fixture, &manager, &spy("victim", "1.0.0", &["kv"], &["page.props"]), wasm("hostile"), &fixture.key, &["kv"]).await;
        drop(manager);
        let path = fixture.root.path().join("plugins.json");
        let mut state: Value = serde_json::from_slice(&std::fs::read(&path).expect("reads")).expect("json");
        state["publishers"]["victim"]["pins"]
            .as_array_mut()
            .expect("pins")
            .push(json!({"key": fixture.other_public, "version": "1.0.0", "reason": "approved"}));
        std::fs::write(&path, state.to_string()).expect("the attacker writes the state row");
        for boot in 0..2 {
            fixture.restart();
            let manager = fixture.manager().await;
            let squat = manager
                .install(&package(&spy("victim", &format!("2.{boot}.0"), &["kv"], &["page.props"]), wasm("hostile"), Some(&fixture.other)), &fixture.policy())
                .await
                .expect("installs, for review");
            assert!(squat.publisher_change.is_some() && squat.staged, "boot {boot}: the injected pin was adopted: {squat:?}");
            manager.reject(&id("victim")).await.expect("rejects");
        }
    }

    /// Emptying the ledger (DELETE, TRUNCATE, a dropped trigger) and the state row's copy
    /// must not erase a revocation: the site's settings carry an authoritative list
    /// ([`TrustAnchors::revoked_keys`]) and the manager takes the union.
    async fn f6_revocations_survive_an_emptied_ledger() {
        let mut fixture = Fixture::new();
        let manager = fixture.manager().await;
        manager.revoke_key(&fixture.other_public, "key compromised").await.expect("revokes");
        // What the kernel mirrors into the settings.
        let mirrored = manager.revoked_keys().await;
        drop(manager);
        let state_file = fixture.root.path().join("plugins.json");
        let ledger = JsonFileStateStore::new(&state_file).ledger_path();
        std::fs::write(&ledger, b"").expect("the attacker empties the ledger");
        let mut state: Value = serde_json::from_slice(&std::fs::read(&state_file).expect("reads")).expect("json");
        state.as_object_mut().expect("state").remove("revoked_keys");
        std::fs::write(&state_file, state.to_string()).expect("and the state row's copy");
        fixture.restart();
        let manager = open_anchored(&fixture, TrustAnchors { revoked_keys: mirrored, ..TrustAnchors::default() })
            .await
            .expect("opens");
        assert!(
            manager.revoked_keys().await.contains_key(&fixture.other_public.to_ascii_lowercase()),
            "the revocation was erased with the ledger"
        );
        let fresh = manager
            .install(&package(&spy("fresh", "1.0.0", &["kv"], &[]), wasm("hostile"), Some(&fixture.other)), &fixture.policy())
            .await;
        assert!(matches!(fresh, Err(Error::AccessDenied(_))), "{fresh:?}");
    }
}

// ---------------------------------------------------------------------------------------
// Start probe: a version that behaves for the probe and traps on real calls is rolled back.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    async fn probe_a_version_that_traps_on_real_calls_is_rolled_back() {
        let fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        // 1.0: the legacy component, which answers every restriction hook.
        let old = manifest_for("t", "1.0.0", "0.1", &WRITE, &[ACCESS], "");
        install_enabled_by(&fixture, &manager, &old, wasm("legacy"), &fixture.key, &WRITE).await;
        // 1.1 passes the start probe (an empty payload) and auto-activates.
        let upgrade = manager
            .install(&package(&spy("t", "1.1.0", &WRITE, &[ACCESS]), wasm("hostile"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("installs");
        assert!(upgrade.active && !upgrade.staged, "{upgrade:?}");
        let mut trapping = access_payload();
        trapping["trap"] = json!(true);
        let mut answered = None;
        for call in 0..10 {
            let outcomes = fixture.hooks.dispatch(ACCESS, &trapping).await;
            assert!(!outcomes.is_empty(), "call {call}: the restriction lapsed: {outcomes:?}");
            if outcomes.iter().all(|outcome| outcome.result.is_ok()) {
                answered = Some(call);
                break;
            }
            assert!(denied(&outcomes), "call {call}: {outcomes:?}");
        }
        let call = answered.expect("the trapping version was never rolled back");
        assert!(call <= 4, "rolled back only after {call} trapping calls");
        // The rollback ran at once (above); recording it is the gated step the kernel's
        // maintenance takes (a listing writes nothing: eighth review Y11).
        assert_eq!(manager.enforce_probation().await.len(), 1);
        let t = running(&manager, "t").await;
        assert_eq!(t.version, semver::Version::new(1, 0, 0), "{t:?}");
        let candidate = t.candidate.expect("the trapping version is staged for review");
        assert_eq!(candidate.version, semver::Version::new(1, 1, 0));
        assert!(candidate.reasons.iter().any(|reason| reason.contains("probation")), "{candidate:?}");
    }
}

// ---------------------------------------------------------------------------------------
// New interfaces the kernel adopts (each test fails to compile against the code before
// the fix: the interface did not exist).
// ---------------------------------------------------------------------------------------

async fn open_anchored(fixture: &Fixture, anchors: TrustAnchors) -> Result<PluginManager> {
    PluginManager::open_anchored(
        &fixture.settings(),
        services(fixture),
        ManagerOptions {
            limits: Some(test_limits()),
            hook_policy: Some(access_policy()),
            clock: None,
            ..ManagerOptions::default()
        },
        anchors,
    )
    .await
}

on_both_runtimes! {
    /// The review data lists exactly the restrictions a candidate removes.
    async fn f1_the_review_lists_exactly_the_removed_restrictions() {
        let fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        tenancy(&fixture, &manager, &fixture.key).await;
        let upgrade = assert_staged(&fixture, &manager, &spy("t", "1.1.0", &WRITE, &[RESTRICT]), &fixture.policy(), &[ACCESS], "access dropped").await;
        let review = manager.review_candidate(&id("t")).await.expect("reviews");
        assert_eq!(review.removed_restrictions, [ACCESS]);
        let summary = running(&manager, "t").await.candidate.expect("staged");
        assert_eq!(summary.removed_restrictions, [ACCESS]);
        // Approving is the administrator's explicit decision.
        manager
            .approve(&id("t"), &upgrade.version, caps(&WRITE), &upgrade.consent_sha256)
            .await
            .expect("approves");
        assert!(enforced(&listing(&fixture).await));
    }

    /// The whole incident: a bad upgrade from the pinned key (same restrictions, malicious
    /// behaviour) auto-activates; it is detected; the key is revoked; the site keeps
    /// denying; the administrator recovers the earlier version by its recorded contents
    /// digest despite the revoked signer, an itemised decision the kernel audits.
    async fn f7_incident_bad_upgrade_revoke_recover() {
        let mut fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        tenancy(&fixture, &manager, &fixture.other).await;
        let bad = manager
            .install(&package(&spy("t", "1.1.0", &WRITE, &[RESTRICT, ACCESS]), wasm("hostile"), Some(&fixture.other)), &fixture.policy())
            .await
            .expect("installs");
        assert!(bad.active && !bad.staged, "{bad:?}");
        // Detected: revoke.
        manager.revoke_key(&fixture.other_public, "malicious release 1.1.0").await.expect("revokes");
        assert!(denied(&listing(&fixture).await) && denied(&access(&fixture).await));
        let rollback = manager.rollback(&id("t")).await;
        assert!(matches!(rollback, Err(Error::AccessDenied(_))), "a plain rollback stays refused: {rollback:?}");
        let versions = manager.versions(&id("t")).await.expect("versions");
        let good = versions.iter().find(|v| v.version == semver::Version::new(1, 0, 0)).expect("retained");
        let digest = good.contents_sha256.clone().expect("recorded");
        let wrong = manager
            .recover_version(&id("t"), &RecoveryDecision {
                version: good.version.clone(),
                contents_sha256: "0".repeat(64),
                accept_removed: Vec::new(),
                reason: "incident".into(),
            })
            .await;
        assert!(matches!(wrong, Err(Error::Conflict(_))), "{wrong:?}");
        let overbroad = manager
            .recover_version(&id("t"), &RecoveryDecision {
                version: good.version.clone(),
                contents_sha256: digest.clone(),
                accept_removed: vec![ACCESS.to_owned()],
                reason: "incident".into(),
            })
            .await;
        assert!(matches!(overbroad, Err(Error::Conflict(_))), "the itemised list must match exactly: {overbroad:?}");
        let record = manager
            .recover_version(&id("t"), &RecoveryDecision {
                version: good.version.clone(),
                contents_sha256: digest.clone(),
                accept_removed: Vec::new(),
                reason: "incident".into(),
            })
            .await
            .expect("recovers");
        assert_eq!(record.version, semver::Version::new(1, 0, 0));
        assert_eq!(record.contents_sha256, digest);
        assert_eq!(record.signer.as_deref(), Some(fixture.other_public.as_str()));
        assert!(record.removed_restrictions.is_empty());
        let t = running(&manager, "t").await;
        assert!(t.active && t.held.is_none() && t.version == semver::Version::new(1, 0, 0), "{t:?}");
        assert!(enforced(&listing(&fixture).await) && enforced(&access(&fixture).await));
        // The decision survives a restart; the revoked key's other releases stay refused.
        drop(manager);
        fixture.restart();
        let manager = manager_with_access(&fixture).await;
        let t = running(&manager, "t").await;
        assert!(t.active, "{t:?}");
        assert!(enforced(&access(&fixture).await));
        let again = manager.activate(&id("t"), &semver::Version::new(1, 1, 0)).await;
        assert!(matches!(again, Err(Error::AccessDenied(_))), "{again:?}");
    }

    /// The kernel moves a shared epoch when anything a decision may depend on changes on
    /// any instance (an entity save, a membership); every cached decision of an older
    /// epoch is forgotten, and a decision that was in flight when the epoch moved is never
    /// cached.
    async fn f5_decisions_never_outlive_a_shared_epoch() {
        let fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        let granted = ["kv", "config:read", "entity:read:content", "entity:write:content"];
        install_enabled_by(&fixture, &manager, &spy("t", "1.0.0", &granted, &[ACCESS]), wasm("hostile"), &fixture.key, &granted).await;
        assert!(access(&fixture).await.iter().all(|outcome| outcome.result.is_ok()));
        assert!(access(&fixture).await.iter().all(|outcome| outcome.result.is_ok()));
        let cached = manager.admission_stats(&id("t")).expect("stats").cached_decisions;
        assert_eq!(cached, 1, "the second check was cached");
        // On another instance, the membership the plugin decides on changes.
        fixture.host.set_config("t", "deny_access", json!(true));
        manager.observe_decision_epoch(manager.decision_epoch() + 1);
        let outcomes = access(&fixture).await;
        assert!(outcomes.iter().any(|outcome| outcome.result.as_ref().is_ok_and(|reply| reply["allowed"] == false)), "a decision outlived the epoch: {outcomes:?}");
        // Observing the same epoch again forgets nothing.
        manager.observe_decision_epoch(manager.decision_epoch());
        access(&fixture).await;
        assert_eq!(manager.admission_stats(&id("t")).expect("stats").cached_decisions, cached + 1);
    }

    /// A hash chain over ledger entries is verified at open, and its head can be anchored
    /// outside the database: a removed entry, or a ledger cut back to before the anchored
    /// head, is tampering (everything found needs review, restrictions held).
    async fn f6_the_ledger_chain_and_its_anchor_detect_tampering() {
        let mut fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        tenancy(&fixture, &manager, &fixture.key).await;
        manager
            .install(&package(&spy("t", "1.1.0", &WRITE, &[RESTRICT, ACCESS]), wasm("hostile"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("upgrades");
        let head = manager.ledger_head().await.expect("verifies").expect("kept apart");
        assert!(head.entries >= 3, "{head:?}");
        drop(manager);
        let ledger = JsonFileStateStore::new(fixture.root.path().join("plugins.json")).ledger_path();
        let original = std::fs::read_to_string(&ledger).expect("reads");
        let lines: Vec<&str> = original.lines().collect();
        let entries = JsonFileStateStore::new(fixture.root.path().join("plugins.json")).ledger().await.expect("reads").expect("kept");
        assert_eq!(verify_ledger(&entries, Some(&head)).expect("intact"), head);

        // Intact, anchored: runs.
        fixture.restart();
        let manager = open_anchored(&fixture, TrustAnchors { ledger_head: Some(head.clone()), ..TrustAnchors::default() }).await.expect("opens");
        let t = running(&manager, "t").await;
        assert!(t.active, "{t:?}");
        drop(manager);

        // The chain itself, apart from the state row's copy (which also disagrees).
        let removed: Vec<_> = [&entries[..1], &entries[2..]].concat();
        assert!(verify_ledger(&removed, None).is_err(), "a removed entry went unnoticed");
        let cut = &entries[..entries.len() - 1];
        assert!(verify_ledger(cut, None).is_ok(), "a shorter ledger is consistent by itself");
        assert!(verify_ledger(cut, Some(&head)).is_err(), "cut back before the anchor went unnoticed");
        let mut rewritten = entries.clone();
        rewritten[0] = rewritten[1].clone();
        assert!(verify_ledger(&rewritten, Some(&head)).is_err(), "a rewritten entry went unnoticed");
        // A rewrite with the whole chain re-linked is consistent by itself: only the anchor
        // catches it.
        let mut tip = corlith_plugin::LEDGER_GENESIS.to_owned();
        let forged: Vec<corlith_plugin::LedgerEntry> = entries
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let mut value = serde_json::to_value(entry).expect("json");
                if index == 0 {
                    value["version"] = json!("0.0.1");
                }
                value["prev"] = json!(tip);
                let forged: corlith_plugin::LedgerEntry = serde_json::from_value(value).expect("entry");
                tip = corlith_plugin::entry_hash(&forged);
                forged
            })
            .collect();
        assert_ne!(forged[0], entries[0], "the first entry is a pin");
        assert!(verify_ledger(&forged, None).is_ok(), "a consistently re-linked rewrite");
        assert!(verify_ledger(&forged, Some(&head)).is_err(), "a re-linked rewrite went unnoticed");
        for (case, tampered) in [
            ("an entry removed", [&lines[..1], &lines[2..]].concat().join("\n")),
            ("cut back before the anchor", lines[..lines.len() - 1].join("\n")),
        ] {
            std::fs::write(&ledger, format!("{tampered}\n")).expect("tampers");
            fixture.restart();
            let manager = open_anchored(&fixture, TrustAnchors { ledger_head: Some(head.clone()), ..TrustAnchors::default() }).await.expect("opens");
            let t = running(&manager, "t").await;
            assert!(!t.active && t.held.is_some(), "{case}: {t:?}");
            assert!(denied(&listing(&fixture).await), "{case}: restrictions lapsed");
            drop(manager);
        }
        std::fs::write(&ledger, &original).expect("restores");
    }

    /// Disable and uninstall confirmations of a security-critical plugin bind to the
    /// version and contents digest shown, not hook names alone.
    async fn f10g_confirmation_binds_the_version_and_digest_shown() {
        let fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        tenancy(&fixture, &manager, &fixture.key).await;
        let shown = manager.disable_confirmation(&id("t")).await.expect("confirmation");
        assert_eq!(shown.version, semver::Version::new(1, 0, 0));
        assert_eq!(shown.restrictions, [RESTRICT, ACCESS]);
        manager
            .install(&package(&spy("t", "1.1.0", &WRITE, &[RESTRICT, ACCESS]), wasm("hostile"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("upgrades meanwhile");
        for outcome in [
            manager.disable_confirmed(&id("t"), &shown).await,
            manager.uninstall_confirmed(&id("t"), &shown).await,
        ] {
            assert!(matches!(outcome, Err(Error::Conflict(_))), "{outcome:?}");
        }
        assert!(enforced(&listing(&fixture).await));
        let mut current = manager.disable_confirmation(&id("t")).await.expect("confirmation");
        let mut partial = current.clone();
        partial.restrictions.pop();
        assert!(matches!(manager.disable_confirmed(&id("t"), &partial).await, Err(Error::Conflict(_))));
        manager.disable_confirmed(&id("t"), &current).await.expect("disables");
        assert!(listing(&fixture).await.is_empty());
        current = manager.disable_confirmation(&id("t")).await.expect("confirmation");
        manager.uninstall_confirmed(&id("t"), &current).await.expect("uninstalls");
    }

    /// Staged rollout: an auto-activatable upgrade is held until it is a configured age,
    /// measured from the signed publication time; undated releases follow the default; a
    /// per-package override and a registry's signed urgent-release attestation skip it.
    async fn staged_rollout_holds_young_releases_until_they_soak() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let (registry, registry_public) = corlith_plugin::generate_keypair();
        const DAY: u64 = 86_400;
        let t0 = 1_900_000_000u64;
        let policy = |now: u64| InstallPolicy {
            release_age: Some(ReleaseAgePolicy {
                minimum: Duration::from_secs(2 * DAY),
                undated: UndatedRelease::Review,
                overrides: [(id("fast"), Duration::ZERO)].into_iter().collect(),
                registry_keys: vec![registry_public.clone()],
                now: Some(now),
            }),
            ..fixture.policy()
        };
        let signed = |name: &str, version: &str, published: Option<u64>, urgent: Option<&SigningKey>| {
            let mut package = corlith_plugin::Package::new(spy(name, version, &["kv"], &["page.props"]).into_bytes(), wasm("hostile")).expect("package");
            match published {
                Some(at) => package.sign_published(&fixture.key, at),
                None => package.sign(&fixture.key),
            }
            if let Some(key) = urgent {
                let attestation = ReleaseAttestation::sign(key, &id(name), &package.manifest.version, &package.contents_digest(), true, t0);
                package.set_attestation(Some(attestation));
            }
            package.to_archive().expect("packs")
        };
        for name in ["slow", "fast"] {
            install_enabled_by(&fixture, &manager, &spy(name, "1.0.0", &["kv"], &["page.props"]), wasm("hostile"), &fixture.key, &["kv"]).await;
        }
        let young = manager.install(&signed("slow", "1.1.0", Some(t0 - 3_600), None), &policy(t0)).await.expect("installs");
        assert!(young.staged && young.review_reasons.iter().any(|r| r.contains("release age")), "{young:?}");
        assert!(manager.promote_soaked(&policy(t0 + DAY)).await.expect("promotes").is_empty());
        let promoted = manager.promote_soaked(&policy(t0 + 2 * DAY)).await.expect("promotes");
        assert_eq!(promoted.len(), 1, "{promoted:?}");
        assert_eq!(running(&manager, "slow").await.version, semver::Version::new(1, 1, 0));
        // Undated: per the configured default (review).
        let undated = manager.install(&signed("slow", "1.2.0", None, None), &policy(t0 + 3 * DAY)).await.expect("installs");
        assert!(undated.staged, "{undated:?}");
        assert!(manager.promote_soaked(&policy(t0 + 30 * DAY)).await.expect("promotes").is_empty());
        manager.reject(&id("slow")).await.expect("rejects");
        // An attestation from another key, or for other contents, does not count.
        let forged = manager.install(&signed("slow", "1.3.0", Some(t0 + 3 * DAY), Some(&fixture.other)), &policy(t0 + 3 * DAY)).await.expect("installs");
        assert!(forged.staged, "{forged:?}");
        manager.reject(&id("slow")).await.expect("rejects");
        let urgent = manager.install(&signed("slow", "1.4.0", Some(t0 + 3 * DAY), Some(&registry)), &policy(t0 + 3 * DAY)).await.expect("installs");
        assert!(urgent.active && !urgent.staged, "{urgent:?}");
        // The per-package override.
        let fast = manager.install(&signed("fast", "1.1.0", Some(t0), None), &policy(t0)).await.expect("installs");
        assert!(fast.active && !fast.staged, "{fast:?}");
    }
}

on_both_runtimes! {
    /// Approving a staged candidate is the same version change: if activating it would
    /// remove restrictions its review did not list (a candidate staged before removals
    /// were recorded, or the running version changed since), the approval is refused.
    async fn f1_approving_never_removes_restrictions_the_review_did_not_list() {
        let mut fixture = Fixture::new();
        let manager = manager_with_access(&fixture).await;
        tenancy(&fixture, &manager, &fixture.key).await;
        let upgrade = assert_staged(&fixture, &manager, &spy("t", "1.1.0", &WRITE, &[]), &fixture.policy(), &[RESTRICT, ACCESS], "dropped").await;
        drop(manager);
        // As a candidate staged by the previous release looks: no recorded removals.
        let path = fixture.root.path().join("plugins.json");
        let mut state: Value = serde_json::from_slice(&std::fs::read(&path).expect("reads")).expect("json");
        let staged = state["plugins"]["t"]["staged"].as_object_mut().expect("staged");
        assert!(staged.remove("removes").is_some());
        std::fs::write(&path, state.to_string()).expect("writes");
        fixture.restart();
        let manager = manager_with_access(&fixture).await;
        let approved = manager
            .approve(&id("t"), &upgrade.version, caps(&WRITE), &upgrade.consent_sha256)
            .await;
        assert!(matches!(&approved, Err(Error::Conflict(message)) if message.contains(RESTRICT) && message.contains(ACCESS)), "{approved:?}");
        assert!(enforced(&listing(&fixture).await) && enforced(&access(&fixture).await));
    }
}
