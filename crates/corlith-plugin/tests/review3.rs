//! Exploit tests for the plugin-crate findings of the third security review
//! (`docs/security/reviews/2026-12-11-third-review.md`): T2, T4, T5 and the Part 1
//! residuals of L6, N2 (b–e), M5 and C1, plus staging hygiene. Each test performs the
//! attack the review describes (and its variants on the other paths to the same sink) and
//! asserts that it fails; the test names carry the finding id.

mod common;

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use common::{Fixture, caps, id, manifest, minimal, package, test_limits, wasm};
use corlith_core::hooks::HookOutcome;
use corlith_core::{Error, Identifier, Result};
use corlith_plugin::capability::HostName;
use corlith_plugin::hook_policy::Effect;
use corlith_plugin::testing::MemoryHost;
use corlith_plugin::{
    Host, InstallDecision, InstallGate, InstallGateRef, InstallPolicy, InstallReview,
    JsonFileStateStore, Limits, LogLevel, ManagerOptions, ManualClock, OutboundRequest,
    OutboundResponse, PluginManager, PluginRequest, PluginServices, PluginStateStore, PluginStatus,
    Runtime,
};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};

// ---------------------------------------------------------------------------------------
// Shared helpers.
// ---------------------------------------------------------------------------------------

/// A host whose `log` takes `cost` of injected time, which is charged like the guest's own: a
/// plugin that says what it does "takes" that long per call, with no wall-clock sleep.
struct ClockedHost {
    inner: Arc<MemoryHost>,
    clock: Arc<ManualClock>,
    cost: Duration,
    /// Real time each `kv_set` waits first (lets concurrent calls queue up meanwhile).
    pause: Duration,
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
        if !self.pause.is_zero() {
            tokio::time::sleep(self.pause).await;
        }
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

/// A manager over the fixture's services whose admission control reads `clock`, and whose
/// plugins' `log` costs `cost` of that clock.
async fn clocked_manager(
    fixture: &Fixture,
    clock: &Arc<ManualClock>,
    cost: Duration,
    pause: Duration,
    limits: Limits,
) -> PluginManager {
    let services = PluginServices {
        runtime: Runtime::shared().expect("runtime"),
        host: Arc::new(ClockedHost {
            inner: fixture.host.clone(),
            clock: clock.clone(),
            cost,
            pause,
        }),
        hooks: fixture.hooks.clone(),
        permissions: fixture.permissions.clone(),
        state: Arc::new(JsonFileStateStore::new(
            fixture.root.path().join("plugins.json"),
        )),
    };
    PluginManager::open_with_options(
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
    .expect("manager opens")
}

/// A manifest running the hostile component (whose unknown hooks record what they saw)
/// under `id`, with capabilities, hooks and dependencies.
fn spy(
    id: &str,
    version: &str,
    capabilities: &[&str],
    hooks: &[&str],
    dependencies: &[(&str, &str)],
) -> String {
    let list = capabilities
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let mut text = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"{version}\"\napi_version = \"0.3\"\n\
         capabilities = [{list}]\n"
    );
    if !dependencies.is_empty() {
        let deps = dependencies
            .iter()
            .map(|(name, requirement)| format!("{name} = \"{requirement}\""))
            .collect::<Vec<_>>()
            .join(", ");
        text.push_str(&format!("dependencies = {{ {deps} }}\n"));
    }
    for hook in hooks {
        text.push_str(&format!("\n[[hooks]]\nname = \"{hook}\"\n"));
    }
    text
}

const RESTRICT: &str = "entity.content.restrict_query";
const ACCESS: &str = "entity.content.access";
const WRITE: [&str; 4] = ["log", "kv", "entity:read:content", "entity:write:content"];
const ACCOUNT: &str = "01900000-0000-7000-8000-000000000001";
const ADMIN: &str = "01900000-0000-7000-8000-0000000000ad";

fn restrict_payload() -> Value {
    json!({
        "entity_type": "content",
        "subtype": null,
        "query": {"subtypes": ["article"], "owner": ACCOUNT, "title_contains": "salary review of jane", "status": null, "conditions": [], "limit": 10, "offset": 0},
        "context": {
            "kind": "principal",
            "account": ACCOUNT,
            "roles": ["authenticated", "editor"],
            "admin": false,
            "permissions": ["content.view_published"],
        },
    })
}

fn access_payload(account: Option<&str>, entity: u64) -> Value {
    json!({
        "operation": "view",
        "entity_type": "content",
        "subtype": "article",
        "entity": {"entity_type": "content", "id": entity.to_string(), "revision_id": 1},
        "account": account,
        "roles": [],
        "allowed": true,
    })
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

/// The tenancy plugin of another publisher: restricts listings and access to `content`,
/// and depends on `p_lib ^1`.
async fn tenancy_on_p_lib(fixture: &Fixture, manager: &PluginManager, tenancy_key: &SigningKey) {
    manager
        .hook_policy()
        .register_entity_event("access", Effect::Collect);
    install_enabled_by(
        fixture,
        manager,
        &minimal("p_lib", "1.0.0", &[]),
        wasm("hello"),
        &fixture.key,
        &["log", "kv"],
    )
    .await;
    install_enabled_by(
        fixture,
        manager,
        &spy(
            "tenancy",
            "1.0.0",
            &WRITE,
            &[RESTRICT, ACCESS],
            &[("p_lib", "^1")],
        ),
        wasm("hostile"),
        tenancy_key,
        &WRITE,
    )
    .await;
}

/// The outcomes of a listing's `restrict_query` (empty: nothing restricts it at all).
async fn listing(fixture: &Fixture) -> Vec<HookOutcome> {
    fixture.hooks.dispatch(RESTRICT, &restrict_payload()).await
}

/// Whether the tenancy restriction still applies to a listing: some handler answered
/// (its restriction, or a denial). An empty outcome list is the fail-open state.
fn restricted(outcomes: &[HookOutcome]) -> bool {
    !outcomes.is_empty()
}

fn denied(outcomes: &[HookOutcome]) -> bool {
    !outcomes.is_empty() && outcomes.iter().all(|outcome| outcome.result.is_err())
}

fn listed(
    manager_list: &[corlith_plugin::InstalledPlugin],
    name: &str,
) -> corlith_plugin::InstalledPlugin {
    manager_list
        .iter()
        .find(|plugin| plugin.id == id(name))
        .unwrap_or_else(|| panic!("{name} is listed"))
        .clone()
}

// ---------------------------------------------------------------------------------------
// T2: absence is never fail-open.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    /// The reviewer's scenario: P's routine `p_lib` upgrade would suspend T (another
    /// publisher) and with it T's restrictions. It is staged for review; T keeps running.
    /// Approving it (an explicit administrator decision) holds T with denying stubs.
    async fn t2_a_dependency_upgrade_never_lifts_another_publishers_restrictions() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        tenancy_on_p_lib(&fixture, &manager, &fixture.other).await;
        assert!(restricted(&listing(&fixture).await));
        let upgrade = manager
            .install(
                &package(&minimal("p_lib", "2.0.0", &[]), wasm("hello"), Some(&fixture.key)),
                &fixture.policy(),
            )
            .await
            .expect("installs");
        assert!(upgrade.staged, "auto-activated past another publisher's dependent: {upgrade:?}");
        assert!(
            upgrade.review_reasons.iter().any(|reason| reason.contains("tenancy")),
            "{:?}",
            upgrade.review_reasons
        );
        let listing_now = listing(&fixture).await;
        assert!(restricted(&listing_now), "the listing lost its restriction");
        assert!(listed(&manager.list().await.expect("lists"), "tenancy").active);

        // The administrator approves anyway: T is held, and its restrictions now deny.
        manager
            .approve(&id("p_lib"), &upgrade.version, caps(&["log", "kv"]), &upgrade.consent_sha256)
            .await
            .expect("approves");
        let tenancy = listed(&manager.list().await.expect("lists"), "tenancy");
        assert!(!tenancy.active && tenancy.held.is_some(), "{tenancy:?}");
        assert!(denied(&listing(&fixture).await), "a held tenancy plugin stopped restricting");
        let access = fixture.hooks.dispatch(ACCESS, &access_payload(Some(ACCOUNT), 1)).await;
        assert!(denied(&access), "{access:?}");
    }

    /// A same-publisher upgrade still auto-activates (the owner's trust decision), but the
    /// dependent it suspends keeps denying until an administrator disables it, and the
    /// review says that disabling removes the restrictions.
    async fn t2_a_held_dependent_keeps_denying_until_an_administrator_decides() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        tenancy_on_p_lib(&fixture, &manager, &fixture.key).await;
        let upgrade = manager
            .install(
                &package(&minimal("p_lib", "2.0.0", &[]), wasm("hello"), Some(&fixture.key)),
                &fixture.policy(),
            )
            .await
            .expect("installs");
        assert!(upgrade.active && !upgrade.staged, "{upgrade:?}");
        let tenancy = listed(&manager.list().await.expect("lists"), "tenancy");
        assert_eq!(tenancy.status, PluginStatus::NeedsReview);
        assert!(tenancy.security_critical && !tenancy.active);
        assert!(tenancy.held.as_deref().is_some_and(|why| why.contains("p_lib")), "{tenancy:?}");
        let outcomes = listing(&fixture).await;
        assert!(denied(&outcomes), "suspension removed the restriction: {outcomes:?}");
        // A payload about another entity type is not addressed to it.
        let other = json!({"entity_type": "user", "context": null});
        let outcomes = fixture.hooks.dispatch(RESTRICT, &other).await;
        assert!(outcomes.iter().all(|outcome| outcome.result.is_ok()), "{outcomes:?}");
        let review = manager.review(&id("tenancy")).await.expect("review");
        assert!(review.security_critical);
        assert_eq!(review.restrictions, [RESTRICT, ACCESS]);
        let warning = review.disable_warning.expect("a security-critical plugin warns");
        assert!(warning.contains("removes these restrictions") && warning.contains(RESTRICT));
        // Re-enabling needs the dependency in range; disabling is the explicit decision.
        assert!(manager.enable(&id("tenancy"), caps(&WRITE)).await.is_err());
        assert!(denied(&listing(&fixture).await));
        manager.disable(&id("tenancy")).await.expect("disables");
        assert!(listing(&fixture).await.is_empty(), "disabled: the administrator's decision");
        assert!(listed(&manager.list().await.expect("lists"), "tenancy").held.is_none());
    }

    /// Boot: a security-critical plugin whose files are corrupt, missing, or whose
    /// dependency did not start keeps denying.
    async fn t2_a_plugin_that_cannot_start_at_boot_keeps_denying() {
        for breakage in ["corrupt", "missing", "dependency", "legacy"] {
            let mut fixture = Fixture::new();
            let manager = fixture.manager().await;
            tenancy_on_p_lib(&fixture, &manager, &fixture.key).await;
            drop(manager);
            let plugins = fixture.root.path().join("plugins");
            match breakage {
                "corrupt" => std::fs::write(plugins.join("tenancy/1.0.0/plugin.wasm"), b"x")
                    .expect("corrupts"),
                "missing" => std::fs::remove_dir_all(plugins.join("tenancy/1.0.0")).expect("removes"),
                // A record written before restrictions were recorded, with corrupt code:
                // the stubs come from the manifest on disk.
                "legacy" => {
                    let path = fixture.root.path().join("plugins.json");
                    let mut state: Value =
                        serde_json::from_slice(&std::fs::read(&path).expect("reads")).expect("json");
                    let record = state["plugins"]["tenancy"].as_object_mut().expect("record");
                    assert!(record.remove("restrictions").is_some(), "restrictions are recorded");
                    std::fs::write(&path, state.to_string()).expect("writes");
                    std::fs::write(plugins.join("tenancy/1.0.0/plugin.wasm"), b"x").expect("corrupts");
                }
                _ => std::fs::write(plugins.join("p_lib/1.0.0/plugin.wasm"), b"x").expect("corrupts"),
            }
            fixture.restart();
            let manager = fixture.manager().await;
            let tenancy = listed(&manager.list().await.expect("lists"), "tenancy");
            assert!(!tenancy.active && tenancy.held.is_some(), "{breakage}: {tenancy:?}");
            let outcomes = listing(&fixture).await;
            assert!(denied(&outcomes), "{breakage}: absent at boot means unrestricted: {outcomes:?}");
            // An explicit uninstall lifts it.
            if breakage != "dependency" {
                manager.disable(&id("tenancy")).await.expect("disables");
                manager.uninstall(&id("tenancy")).await.expect("uninstalls");
                assert!(listing(&fixture).await.is_empty(), "{breakage}");
            }
        }
    }

    /// A reload elsewhere (the kernel rebuilds its manager and removes the old manager's
    /// registrations of a plugin that is no longer running) never removes the stubs.
    async fn t2_a_state_reload_never_lifts_restrictions() {
        let fixture = Fixture::new();
        let first = fixture.manager().await;
        tenancy_on_p_lib(&fixture, &first, &fixture.key).await;
        let provider = "plugin:tenancy";
        let old = fixture.hooks.handlers_of(provider);
        std::fs::write(
            fixture.root.path().join("plugins/tenancy/1.0.0/plugin.wasm"),
            b"x",
        )
        .expect("corrupts");
        // The rebuild, as `corlith_kernel::plugins::Plugins::refresh` does it.
        let second = fixture.manager().await;
        fixture.hooks.remove_handlers(provider, &old);
        let running = second.list().await.expect("lists");
        if !listed(&running, "tenancy").active {
            fixture.hooks.remove_provider(provider);
            fixture.permissions.remove_provider(provider);
        }
        drop(first);
        let outcomes = listing(&fixture).await;
        assert!(denied(&outcomes), "a reload left the listing unrestricted: {outcomes:?}");
    }
}

// ---------------------------------------------------------------------------------------
// T4: anonymous load can never deny administrators; a popular page costs one call per TTL.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    /// The reviewer's test: an `access` plugin taking 10 ms; 300 anonymous requests per
    /// second for 10 s (each for another entity, so nothing is cached); an
    /// administrator's view still succeeds, every second.
    async fn t4_anonymous_load_never_denies_an_administrator() {
        let fixture = Fixture::new();
        let clock = Arc::new(ManualClock::new());
        let manager = clocked_manager(&fixture, &clock, Duration::from_millis(10), Duration::ZERO, test_limits()).await;
        manager.hook_policy().register_entity_event("access", Effect::Collect);
        fixture
            .install_enabled(&manager, &spy("guard", "1.0.0", &WRITE, &[ACCESS], &[]), wasm("hostile"), &WRITE)
            .await;
        let start = clock.elapsed();
        let mut anonymous_denied = 0;
        let mut entity = 0;
        for second in 0..10u32 {
            for request in 0..300u32 {
                clock.set(start + Duration::from_secs(second.into()) + Duration::from_secs(1) * request / 300);
                entity += 1;
                let outcomes = fixture.hooks.dispatch(ACCESS, &access_payload(None, entity)).await;
                if outcomes.iter().any(|outcome| outcome.result.is_err()) {
                    anonymous_denied += 1;
                }
            }
            clock.set(start + Duration::from_secs(second.into()) + Duration::from_millis(999));
            for admin in [
                json!({"principal_class": "administrator", "account": ADMIN}),
                json!({"account": ADMIN}),
            ] {
                entity += 1;
                let mut payload = access_payload(Some(ADMIN), entity);
                payload.as_object_mut().expect("object").extend(admin.as_object().expect("object").clone());
                let outcomes = fixture.hooks.dispatch(ACCESS, &payload).await;
                assert_eq!(outcomes.len(), 1);
                let reply = outcomes[0].result.as_ref().unwrap_or_else(|error| {
                    panic!("second {second}: an administrator was denied under anonymous load: {error}")
                });
                assert_ne!(reply["allowed"], false);
            }
        }
        // The anonymous load did exhaust the anonymous share (the lever is bounded, not
        // absent): uncached anonymous checks failed closed.
        assert!(anonymous_denied > 0, "the anonymous partition was never exhausted");
        let stats = manager.admission_stats(&id("guard")).expect("stats");
        assert!(stats.refused_budget > 0, "{stats:?}");
    }

    /// A popular page: 3,000 anonymous views of the same entity over 10 s cost one plugin
    /// call per decision TTL, and all are allowed.
    async fn t4_a_popular_page_costs_one_plugin_call_per_ttl() {
        let fixture = Fixture::new();
        let clock = Arc::new(ManualClock::new());
        let manager = clocked_manager(&fixture, &clock, Duration::from_millis(10), Duration::ZERO, test_limits()).await;
        manager.hook_policy().register_entity_event("access", Effect::Collect);
        fixture
            .install_enabled(&manager, &spy("guard", "1.0.0", &WRITE, &[ACCESS], &[]), wasm("hostile"), &WRITE)
            .await;
        let start = clock.elapsed();
        for view in 0..3_000u32 {
            clock.set(start + Duration::from_secs(10) * view / 3_000);
            let outcomes = fixture.hooks.dispatch(ACCESS, &access_payload(None, 7)).await;
            assert!(outcomes[0].result.is_ok(), "view {view}: {outcomes:?}");
        }
        let calls = fixture
            .host
            .calls_by("guard")
            .into_iter()
            .filter(|call| call.operation == "kv_set")
            .count();
        assert!((1..=3).contains(&calls), "{calls} plugin calls for one popular page");
        let stats = manager.admission_stats(&id("guard")).expect("stats");
        assert!(stats.cached_decisions >= 2_990, "{stats:?}");
        // A change to the entity (its revision) is another decision; invalidation forgets.
        let mut changed = access_payload(None, 7);
        changed["entity"]["revision_id"] = json!(2);
        fixture.hooks.dispatch(ACCESS, &changed).await;
        manager.invalidate_decisions(Some("content"));
        fixture.hooks.dispatch(ACCESS, &access_payload(None, 7)).await;
        let after = fixture.host.calls_by("guard").into_iter().filter(|call| call.operation == "kv_set").count();
        assert_eq!(after, calls + 2);
    }

    /// Eight (here: four, with smaller limits) zero-capability plugins sleeping on
    /// `page.props` can no longer occupy the capacity restriction hooks need.
    async fn t4_page_decoration_never_starves_restriction_hooks() {
        let fixture = Fixture::new();
        let limits = Limits {
            max_concurrent_calls: 8,
            max_queued_calls: 0,
            max_concurrent_calls_per_plugin: 2,
            max_queued_calls_per_plugin: 0,
            ..test_limits()
        };
        let manager = Arc::new(fixture.manager_with(limits).await);
        manager.hook_policy().register_entity_event("access", Effect::Collect);
        for n in 0..4 {
            let text = spy(&format!("deco_{n}"), "1.0.0", &["kv"], &["page.props"], &[]);
            fixture.install_enabled(&manager, &text, wasm("hostile"), &["kv"]).await;
        }
        fixture
            .install_enabled(&manager, &spy("guard", "1.0.0", &WRITE, &[ACCESS], &[]), wasm("hostile"), &WRITE)
            .await;
        let mut pages = Vec::new();
        for _ in 0..12 {
            let hooks = fixture.hooks.clone();
            pages.push(tokio::spawn(async move {
                hooks.filter("page.props", json!({"site": {}, "sleep_ms": 800})).await
            }));
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
        let started = Instant::now();
        let outcomes = fixture.hooks.dispatch(ACCESS, &access_payload(None, 1)).await;
        assert!(outcomes[0].result.is_ok(), "page decoration starved an access check: {outcomes:?}");
        assert!(started.elapsed() < Duration::from_millis(500), "{:?}", started.elapsed());
        for page in pages {
            page.await.expect("joined");
        }
    }
}

// ---------------------------------------------------------------------------------------
// T5: the budget cannot be bypassed through the queue; background lanes are per plugin;
// state refreshes never reset admission state.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    async fn t5_queued_calls_cannot_overshoot_the_budget() {
        let fixture = Fixture::new();
        let clock = Arc::new(ManualClock::new());
        let limits = Limits {
            call_budget: Duration::from_millis(1_000),
            call_budget_interval: Duration::from_secs(30),
            max_concurrent_calls_per_plugin: 1,
            max_queued_calls_per_plugin: 32,
            ..test_limits()
        };
        let manager = Arc::new(clocked_manager(&fixture, &clock, Duration::from_millis(100), Duration::from_millis(20), limits).await);
        fixture
            .install_enabled(&manager, &spy("hostile", "1.0.0", &["log", "kv"], &["hostile.work"], &[]), wasm("hostile"), &["log", "kv"])
            .await;
        let mut calls = Vec::new();
        for n in 0..20 {
            let manager = manager.clone();
            calls.push(tokio::spawn(async move {
                manager.call_hook(&id("hostile"), "hostile.work", json!({"n": n})).await
            }));
        }
        let mut ran = 0;
        for call in calls {
            match call.await.expect("joined") {
                Ok(_) => ran += 1,
                Err(error) => assert!(error.to_string().contains("budget"), "{error}"),
            }
        }
        // The unattributed share is 20 % of 1 s: two calls of 100 ms.
        assert!(ran <= 3, "{ran} queued calls of 100 ms ran on a 200 ms budget");
    }

    /// The reviewer's test: plugin A sleeps on `entity.saved`; plugin B's audit handler
    /// receives every one of 100 saves.
    async fn t5_one_plugins_sleeping_notifications_never_drop_anothers() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let read = ["kv", "entity:read:content"];
        fixture
            .install_enabled(&manager, &spy("sleeper", "1.0.0", &read, &["entity.content.saved"], &[]), wasm("hostile"), &read)
            .await;
        fixture
            .install_enabled(&manager, &spy("audit", "1.0.0", &read, &["entity.content.article.saved"], &[]), wasm("hostile"), &read)
            .await;
        // 100 saves, one after another (each save is a request of its own): the audit
        // handler gets a moment to record each, the sleeper never finishes in time.
        let mut received = 0;
        for n in 0..100u64 {
            let payload = json!({
                "entity_type": "content", "id": n.to_string(), "receipt": n,
                "sleep_ms": 900, "sleep_hook": "entity.content.saved",
            });
            fixture.hooks.dispatch("entity.content.saved", &payload).await;
            fixture.hooks.dispatch("entity.content.article.saved", &payload).await;
            let key = format!("got:entity.content.article.saved:{n}");
            let deadline = Instant::now() + Duration::from_secs(3);
            while fixture.host.kv_value("audit", &key).is_none() && Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            if fixture.host.kv_value("audit", &key).is_some() {
                received += 1;
            }
        }
        manager.settle().await;
        assert_eq!(received, 100, "another plugin's sleeping handlers dropped the audit log");
        let sleeper = manager.admission_stats(&id("sleeper")).expect("stats");
        let audit = manager.admission_stats(&id("audit")).expect("stats");
        assert!(sleeper.dropped_background > 0, "{sleeper:?}");
        assert_eq!(audit.dropped_background, 0, "{audit:?}");
    }

    /// A misbehaving plugin's breaker survives a state reload (a new manager on the same
    /// site) and disabling and re-enabling it.
    async fn t5_a_state_refresh_never_resets_a_misbehaving_plugin() {
        let fixture = Fixture::new();
        let first = fixture.manager().await;
        fixture
            .install_enabled(&first, &manifest("hostile"), wasm("hostile"), &["log", "kv", "http:fetch:api.example.com"])
            .await;
        for _ in 0..5 {
            let trapped = first.call_hook(&id("hostile"), "hostile.panic", json!({})).await;
            assert!(trapped.is_err());
        }
        let second = fixture.manager().await;
        let refused = second.call_hook(&id("hostile"), "hostile.static", json!({})).await;
        assert!(
            matches!(&refused, Err(Error::Plugin(m)) if m.starts_with("suspended")),
            "a reload reset the breaker: {refused:?}"
        );
        second.disable(&id("hostile")).await.expect("disables");
        second
            .enable(&id("hostile"), caps(&["log", "kv", "http:fetch:api.example.com"]))
            .await
            .expect("enables");
        let refused = second.call_hook(&id("hostile"), "hostile.static", json!({})).await;
        assert!(refused.is_err(), "disable/enable reset the breaker: {refused:?}");
        assert!(listed(&second.list().await.expect("lists"), "hostile").suspended);
    }
}

// ---------------------------------------------------------------------------------------
// L6 residual: a content type with a comma list never reaches the browser.
// ---------------------------------------------------------------------------------------

fn viewer(path: &str, query: &str) -> PluginRequest {
    PluginRequest {
        method: "GET".into(),
        path: path.into(),
        query: query.into(),
        principal: corlith_plugin::PluginPrincipal {
            user_id: Some("u1".into()),
            permissions: ["plugin.hostile.view".to_owned()].into_iter().collect(),
        },
        ..PluginRequest::default()
    }
}

on_both_runtimes! {
    async fn l6_a_comma_list_content_type_never_reaches_the_browser() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        fixture
            .install_enabled(&manager, &manifest("hostile"), wasm("hostile"), &["log", "kv", "http:fetch:api.example.com"])
            .await;
        for evil in [
            "text/plain;,text/javascript",
            "text/plain, text/javascript",
            "text/plain;charset=utf-8,text/javascript",
            "text/plain; charset=\"utf-8,\"",
            "text/plain; charset=utf-7",
            "text/plain; charset=utf-8; charset=us-ascii",
            "text/plain; x",
            "text /plain",
            "text/plain\u{b}",
        ] {
            let response = manager
                .handle_request(&id("hostile"), viewer("content-type", &format!("type={}", encode(evil))))
                .await;
            assert!(response.is_err(), "{evil:?} passed: {response:?}");
        }
        for (given, sent) in [
            ("text/plain;charset=\"UTF-8\"", "text/plain; charset=utf-8"),
            ("TEXT/PLAIN ; foo=bar", "text/plain"),
            ("image/png; charset=utf-8", "image/png"),
            ("text/plain;", "text/plain"),
        ] {
            let response = manager
                .handle_request(&id("hostile"), viewer("content-type", &format!("type={}", encode(given))))
                .await
                .unwrap_or_else(|error| panic!("{given:?}: {error}"));
            assert_eq!(response.header("content-type"), Some(sent), "{given:?}");
        }
        // Every other header value is re-serialised from its parsed form too.
        let response = manager
            .handle_request(
                &id("hostile"),
                viewer("headers", "etag=%22a%22%20x&content-language=en%3Bq%3D1&last-modified=yesterday"),
            )
            .await
            .expect("answers");
        for name in ["etag", "content-language", "last-modified"] {
            assert_eq!(response.header(name), None, "malformed `{name}` passed");
        }
        let response = manager
            .handle_request(
                &id("hostile"),
                viewer("headers", "etag=W%2F%22v1%22&content-language=en%2C%20de-CH&last-modified=Sun%2C%2006%20Nov%201994%2008%3A49%3A37%20GMT"),
            )
            .await
            .expect("answers");
        assert_eq!(response.header("etag"), Some("W/\"v1\""));
        assert_eq!(response.header("content-language"), Some("en, de-CH"));
        assert_eq!(response.header("last-modified"), Some("Sun, 06 Nov 1994 08:49:37 GMT"));
    }
}

/// Percent-encode a query value.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------
// N2 residuals: trust is re-checked, revocation is enforced, scopes are strict, pins are
// append-only, bindings never evict the ambiguity mark.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    /// (b) Removing a compromised key from `trusted_keys` stops what it signed: the
    /// installed plugin does not start (it is held: its restrictions deny), it cannot be
    /// enabled, and a staged candidate it signed cannot be approved.
    async fn n2b_an_untrusted_signer_never_runs_again() {
        let mut fixture = Fixture::new();
        let manager = fixture.manager().await;
        tenancy_on_p_lib(&fixture, &manager, &fixture.other).await;
        let candidate = manager
            .install(
                &package(&minimal("p_lib", "1.1.0", &[]).replace("page.props", "p_lib.extra"), wasm("hello"), Some(&fixture.other)),
                &fixture.policy(),
            )
            .await
            .expect("staged: another publisher");
        assert!(candidate.staged);
        drop(manager);
        fixture.restart();
        let mut settings = fixture.settings();
        settings.trusted_keys.retain(|key| key != &fixture.other_public);
        let manager = PluginManager::open(&settings, PluginServices {
            runtime: Runtime::shared().expect("runtime"),
            host: fixture.host.clone(),
            hooks: fixture.hooks.clone(),
            permissions: fixture.permissions.clone(),
            state: Arc::new(JsonFileStateStore::new(fixture.root.path().join("plugins.json"))),
        })
        .await
        .expect("opens");
        let tenancy = listed(&manager.list().await.expect("lists"), "tenancy");
        assert!(!tenancy.active, "a plugin signed by a removed key started");
        assert!(tenancy.held.as_deref().is_some_and(|why| why.contains("no longer trusted")), "{tenancy:?}");
        assert!(denied(&listing(&fixture).await));
        let enabled = manager.enable(&id("tenancy"), caps(&WRITE)).await;
        assert!(matches!(enabled, Err(Error::AccessDenied(_))), "{enabled:?}");
        let approved = manager
            .approve(&id("p_lib"), &candidate.version, caps(&["log", "kv"]), &candidate.consent_sha256)
            .await;
        assert!(matches!(approved, Err(Error::AccessDenied(_))), "{approved:?}");
    }

    /// (b) An explicit, permanent revocation list, distinct from "not trusted": a
    /// revoked key's plugins stop at once (held), nothing it signed installs, activates or
    /// starts again — even while `trusted_keys` still lists it.
    async fn n2b_a_revoked_key_stops_its_plugins_at_once_and_for_good() {
        let mut fixture = Fixture::new();
        let manager = fixture.manager().await;
        tenancy_on_p_lib(&fixture, &manager, &fixture.other).await;
        install_enabled_by(&fixture, &manager, &spy("other_tool", "1.0.0", &["kv"], &["page.props"], &[]), wasm("hostile"), &fixture.other, &["kv"]).await;
        manager
            .install(&package(&spy("other_tool", "1.1.0", &["kv"], &["page.props"], &[]), wasm("hostile"), Some(&fixture.other)), &fixture.policy())
            .await
            .expect("upgrades");
        let stopped = manager.revoke_key(&fixture.other_public, "key compromised").await.expect("revokes");
        assert!(stopped.contains(&id("tenancy")) && stopped.contains(&id("other_tool")));
        let tenancy = listed(&manager.list().await.expect("lists"), "tenancy");
        assert!(!tenancy.active && tenancy.held.is_some(), "{tenancy:?}");
        assert!(denied(&listing(&fixture).await));
        let rollback = manager.rollback(&id("other_tool")).await;
        assert!(matches!(rollback, Err(Error::AccessDenied(_))), "{rollback:?}");
        let fresh = manager
            .install(&package(&spy("fresh", "1.0.0", &["kv"], &[], &[]), wasm("hostile"), Some(&fixture.other)), &fixture.policy())
            .await;
        assert!(matches!(fresh, Err(Error::AccessDenied(_))), "{fresh:?}");
        drop(manager);
        fixture.restart();
        let manager = fixture.manager().await;
        assert!(manager.revoked_keys().await.contains_key(&fixture.other_public.to_ascii_lowercase()));
        assert!(!listed(&manager.list().await.expect("lists"), "tenancy").active);
        assert!(denied(&listing(&fixture).await), "a restart forgot the revocation");
        assert!(matches!(manager.enable(&id("tenancy"), caps(&WRITE)).await, Err(Error::AccessDenied(_))));
        assert!(manager.revoke_key("nope", "x").await.is_err());
        // The administrator's explicit decision lifts the stubs.
        manager.disable(&id("tenancy")).await.expect("disables");
        assert!(listing(&fixture).await.is_empty());
    }

    /// (c) `<hex>@` (an empty prefix) trusts nothing, a scope matches on a segment
    /// boundary (`@acme` never covers `acmecorp_*`), and malformed entries are refused
    /// when the manager opens.
    async fn n2c_key_scopes_need_a_prefix_and_a_segment_boundary() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let empty = InstallPolicy {
            trusted_keys: vec![format!("{}@", fixture.other_public)],
            ..InstallPolicy::default()
        };
        let refused = manager
            .install(&package(&minimal("anything", "1.0.0", &[]), wasm("hello"), Some(&fixture.other)), &empty)
            .await;
        assert!(matches!(refused, Err(Error::AccessDenied(_))), "an empty prefix trusted every id: {refused:?}");
        let scoped = InstallPolicy {
            trusted_keys: vec![format!("{}@acme", fixture.other_public)],
            ..InstallPolicy::default()
        };
        let refused = manager
            .install(&package(&minimal("acmecorp_tool", "1.0.0", &[]), wasm("hello"), Some(&fixture.other)), &scoped)
            .await;
        assert!(matches!(refused, Err(Error::AccessDenied(_))), "`@acme` covered acmecorp_*: {refused:?}");
        for allowed in ["acme", "acme_forms"] {
            manager
                .install(&package(&minimal(allowed, "1.0.0", &[]), wasm("hello"), Some(&fixture.other)), &scoped)
                .await
                .unwrap_or_else(|error| panic!("{allowed}: {error}"));
        }
        let mut settings = fixture.settings();
        settings.trusted_keys.push(format!("{}@", fixture.other_public));
        let opened = PluginManager::open(&settings, PluginServices {
            runtime: Runtime::shared().expect("runtime"),
            host: fixture.host.clone(),
            hooks: fixture.hooks.clone(),
            permissions: fixture.permissions.clone(),
            state: Arc::new(JsonFileStateStore::new(fixture.root.path().join("plugins.json"))),
        })
        .await;
        assert!(matches!(opened, Err(Error::Config(_))), "malformed trusted key accepted");
    }

    /// (d) The publisher ledger is kept apart from the state, append-only: deleting the
    /// state does not reset a pin, and a missing ledger while plugin files exist is
    /// treated as tampering.
    async fn n2d_deleting_the_state_never_resets_a_pin() {
        let mut fixture = Fixture::new();
        let manager = fixture.manager().await;
        fixture.install_enabled(&manager, &minimal("victim", "1.0.0", &[]), wasm("hello"), &["log", "kv"]).await;
        drop(manager);
        let state_file = fixture.root.path().join("plugins.json");
        std::fs::remove_file(&state_file).expect("the attacker deletes the state");
        fixture.restart();
        let manager = fixture.manager().await;
        let squat = manager
            .install(&package(&minimal("victim", "9.0.0", &[]), wasm("hello"), Some(&fixture.other)), &fixture.policy())
            .await
            .expect("installs, for review");
        assert!(squat.publisher_change.is_some(), "the pin was reset with the state: {squat:?}");
        assert_eq!(squat.status, PluginStatus::NeedsReview);
        let ledger = JsonFileStateStore::new(&state_file).ledger().await.expect("reads").expect("kept apart");
        assert!(!ledger.is_empty());
        drop(manager);

        // Both deleted, plugin files still there: tampering.
        std::fs::remove_file(&state_file).expect("removes");
        std::fs::remove_file(JsonFileStateStore::new(&state_file).ledger_path()).expect("removes");
        fixture.restart();
        let manager = fixture.manager().await;
        let again = manager
            .install(&package(&minimal("victim", "9.1.0", &[]), wasm("hello"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("installs, for review");
        assert_eq!(again.status, PluginStatus::NeedsReview, "{again:?}");
        assert!(again.review_reasons.iter().any(|reason| reason.contains("tampering")), "{again:?}");
    }

    /// (e) Foreign stagings no longer append manifest bindings, and the `ambiguous` mark
    /// is never evicted: manifest-only consent stays refused.
    async fn n2e_foreign_stagings_never_restore_manifest_only_consent() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let installed = manager
            .install(&package(&minimal("victim", "1.0.0", &[]), wasm("hello"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("installs");
        manager.uninstall(&id("victim")).await.expect("uninstalls");
        // Same manifest, other contents: the manifest digest is ambiguous for good.
        let again = manager
            .install(&package(&minimal("victim", "1.0.0", &[]), wasm("hostile"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("installs");
        assert_eq!(again.manifest_sha256, installed.manifest_sha256);
        let store = JsonFileStateStore::new(fixture.root.path().join("plugins.json"));
        let bindings = |state: &corlith_plugin::PluginState| state.publishers[&id("victim")].manifests.len();
        let before = bindings(&store.load().await.expect("loads"));
        for version in ["2.0.0", "3.0.0", "4.0.0"] {
            let staged = manager
                .install(&package(&minimal("victim", version, &[]), wasm("hello"), Some(&fixture.other)), &fixture.policy())
                .await
                .expect("staged");
            assert!(staged.staged);
        }
        assert_eq!(bindings(&store.load().await.expect("loads")), before, "stagings appended bindings");
        let manifest_only = manager
            .enable_reviewed(&id("victim"), caps(&["log", "kv"]), &installed.manifest_sha256)
            .await;
        assert!(matches!(manifest_only, Err(Error::Conflict(_))), "{manifest_only:?}");
    }
}

// ---------------------------------------------------------------------------------------
// M5 residual: a version that traps on every call is never swapped in.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    async fn m5_a_version_that_traps_on_every_call_is_never_swapped_in() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        fixture.install_enabled(&manager, &minimal("flaky", "1.0.0", &[]), wasm("hello"), &["log", "kv"]).await;
        let upgrade = manager
            .install(&package(&minimal("flaky", "1.0.1", &[]), wasm("trapper"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("installs");
        assert!(upgrade.staged, "a version that traps on every call was swapped in: {upgrade:?}");
        assert!(upgrade.review_reasons.iter().any(|reason| reason.contains("probe")), "{upgrade:?}");
        let flaky = listed(&manager.list().await.expect("lists"), "flaky");
        assert!(flaky.active && flaky.version == semver::Version::new(1, 0, 0));
        let props = fixture.hooks.filter("page.props", json!({})).await;
        assert_eq!(props["hello"], "Hello, world!");
        // Approving it, or enabling a fresh install of it, fails the same way.
        let approved = manager
            .approve(&id("flaky"), &upgrade.version, caps(&["log", "kv"]), &upgrade.consent_sha256)
            .await;
        assert!(approved.is_err(), "{approved:?}");
        manager
            .install(&package(&minimal("broken", "1.0.0", &[]), wasm("trapper"), Some(&fixture.key)), &fixture.policy())
            .await
            .expect("installs");
        let enabled = manager.enable(&id("broken"), caps(&["log", "kv"])).await;
        assert!(enabled.is_err(), "{enabled:?}");
        assert!(!listed(&manager.list().await.expect("lists"), "broken").active);
    }
}

// ---------------------------------------------------------------------------------------
// C1 residual: listings never reveal the visitor's search terms; the 0.1 adapter
// minimises the same way.
// ---------------------------------------------------------------------------------------

fn legacy_spy(capabilities: &[&str]) -> String {
    let list = capabilities
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "id = \"legacy\"\nname = \"Legacy\"\nversion = \"0.1.0\"\napi_version = \"0.1\"\n\
         capabilities = [{list}]\n\n[[hooks]]\nname = \"{RESTRICT}\"\n\n[[hooks]]\nname = \"{ACCESS}\"\n"
    )
}

on_both_runtimes! {
    async fn c1_listings_never_reveal_the_visitors_search_terms() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        fixture
            .install_enabled(&manager, &spy("hostile", "1.0.0", &WRITE, &[RESTRICT], &[]), wasm("hostile"), &WRITE)
            .await;
        listing(&fixture).await;
        let seen: Value = serde_json::from_str(
            &fixture.host.kv_value("hostile", &format!("seen:{RESTRICT}")).expect("delivered"),
        )
        .expect("json");
        let text = seen.to_string();
        for secret in ["salary", ACCOUNT, "editor", "title_contains", "owner"] {
            assert!(!text.contains(secret), "`{secret}` reached the plugin: {text}");
        }
        assert_eq!(seen["query"], json!({"subtypes": ["article"]}));
        assert_eq!(seen["context"]["permissions"], json!(["content.view_published"]));

        // With `visitor:read` the plugin sees the query as the kernel built it.
        let full = Fixture::new();
        let manager = full.manager().await;
        let granted = ["kv", "entity:read:content", "entity:write:content", "visitor:read"];
        full.install_enabled(&manager, &spy("hostile", "1.0.0", &granted, &[RESTRICT], &[]), wasm("hostile"), &granted)
            .await;
        full.hooks.dispatch(RESTRICT, &restrict_payload()).await;
        let seen = full.host.kv_value("hostile", &format!("seen:{RESTRICT}")).expect("delivered");
        assert!(seen.contains("salary"));
    }

    /// The reviewer did not get to it: a component built against the 0.1 interface gets
    /// exactly the same minimised payloads (the reply of a `collect` hook is what it saw).
    async fn c1_the_0_1_adapter_minimises_the_principal_too() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        manager.hook_policy().register_entity_event("access", Effect::Collect);
        let granted = ["kv", "entity:read:content", "entity:write:content"];
        fixture.install_enabled(&manager, &legacy_spy(&granted), wasm("legacy"), &granted).await;
        let listing = fixture.hooks.dispatch(RESTRICT, &restrict_payload()).await;
        let mut principal = access_payload(Some(ACCOUNT), 1);
        principal["roles"] = json!(["editor"]);
        principal["principal_class"] = json!("authenticated");
        let access = fixture.hooks.dispatch(ACCESS, &principal).await;
        for outcomes in [&listing, &access] {
            let seen = outcomes[0].result.as_ref().expect("answered").to_string();
            for secret in ["salary", ACCOUNT, "editor", "principal_class"] {
                assert!(!seen.contains(secret), "`{secret}` reached a 0.1 plugin: {seen}");
            }
        }
        assert_eq!(access[0].result.as_ref().expect("answered")["authenticated"], true);
        assert_eq!(listing[0].result.as_ref().expect("answered")["query"], json!({"subtypes": ["article"]}));
    }
}

// ---------------------------------------------------------------------------------------
// Staging hygiene and the install gate.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    async fn staging_is_bounded_per_publisher_and_per_site() {
        let fixture = Fixture::new();
        let limits = Limits {
            max_staged_per_publisher: 2,
            max_staged_candidates: 3,
            ..test_limits()
        };
        let manager = fixture.manager_with(limits).await;
        for name in ["one", "two", "three", "four"] {
            fixture.install_enabled(&manager, &minimal(name, "1.0.0", &[]), wasm("hello"), &["log", "kv"]).await;
        }
        let foreign = |name: &str| package(&minimal(name, "2.0.0", &[]), wasm("hello"), Some(&fixture.other));
        let own_widened = |name: &str| {
            package(&minimal(name, "2.0.0", &[]).replace("page.props", &format!("{name}.extra")), wasm("hello"), Some(&fixture.key))
        };
        assert!(manager.install(&foreign("one"), &fixture.policy()).await.expect("staged").staged);
        assert!(manager.install(&foreign("two"), &fixture.policy()).await.expect("staged").staged);
        let third = manager.install(&foreign("three"), &fixture.policy()).await;
        assert!(matches!(third, Err(Error::Conflict(_))), "per-publisher limit: {third:?}");
        // The site-wide limit evicts the oldest candidate.
        assert!(manager.install(&own_widened("three"), &fixture.policy()).await.expect("staged").staged);
        assert!(manager.install(&own_widened("four"), &fixture.policy()).await.expect("staged").staged);
        let listed_now = manager.list().await.expect("lists");
        let staged: Vec<String> = listed_now.iter().filter(|p| p.candidate.is_some()).map(|p| p.id.to_string()).collect();
        assert_eq!(staged.len(), 3, "{staged:?}");
        assert!(!staged.contains(&"one".to_owned()), "the oldest was not evicted: {staged:?}");
        assert!(!fixture.root.path().join("plugins/one").read_dir().expect("dir").any(|entry| {
            entry.expect("entry").file_name().to_string_lossy().starts_with(".candidate")
        }), "the evicted candidate's files were kept");
    }

    /// Compiling packages of a key that is not pinned for the id is rate-limited per key.
    async fn staging_compiles_per_foreign_key_are_bounded() {
        let fixture = Fixture::new();
        let clock = Arc::new(ManualClock::new());
        let manager = clocked_manager(&fixture, &clock, Duration::ZERO, Duration::ZERO, test_limits()).await;
        fixture.install_enabled(&manager, &minimal("target", "1.0.0", &[]), wasm("hello"), &["log", "kv"]).await;
        let mut refused = None;
        for minor in 1..40u64 {
            let outcome = manager
                .install(&package(&minimal("target", &format!("1.{minor}.0"), &[]), wasm("hello"), Some(&fixture.other)), &fixture.policy())
                .await;
            if let Err(error) = outcome {
                refused = Some((minor, error));
                break;
            }
        }
        let (minor, error) = refused.expect("unbounded compilations of foreign candidates");
        assert!(minor <= 13 && error.to_string().contains("compiled"), "{minor}: {error}");
        clock.advance(Duration::from_secs(3_600));
        assert!(manager
            .install(&package(&minimal("target", "2.0.0", &[]), wasm("hello"), Some(&fixture.other)), &fixture.policy())
            .await
            .is_ok());
    }

    /// The hook for the owner's trust decision: an install gate can stage or refuse an
    /// upgrade that would otherwise auto-activate; the default is unchanged.
    async fn install_gate_stages_or_refuses_auto_upgrades() {
        struct StageCritical;
        impl InstallGate for StageCritical {
            fn decide(&self, review: &InstallReview) -> InstallDecision {
                match (review.upgrade, review.security_critical, review.version.major) {
                    (_, _, 9) => InstallDecision::Refuse,
                    (true, true, _) => InstallDecision::Stage,
                    _ => InstallDecision::Auto,
                }
            }
        }
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let policy = InstallPolicy {
            gate: Some(InstallGateRef(Arc::new(StageCritical))),
            ..fixture.policy()
        };
        let guard = |version: &str| spy("guard", version, &WRITE, &[RESTRICT], &[]);
        let installed = manager.install(&package(&guard("1.0.0"), wasm("hostile"), Some(&fixture.key)), &policy).await.expect("installs");
        manager.enable(&installed.id, caps(&WRITE)).await.expect("enables");
        let staged = manager.install(&package(&guard("1.1.0"), wasm("hostile"), Some(&fixture.key)), &policy).await.expect("staged");
        assert!(staged.staged && staged.review_reasons.iter().any(|r| r.contains("install policy")), "{staged:?}");
        let refused = manager.install(&package(&guard("9.0.0"), wasm("hostile"), Some(&fixture.key)), &policy).await;
        assert!(matches!(refused, Err(Error::AccessDenied(_))), "{refused:?}");
        // Without a gate: today's behaviour.
        let auto = manager.install(&package(&guard("1.2.0"), wasm("hostile"), Some(&fixture.key)), &fixture.policy()).await.expect("upgrades");
        assert!(auto.active && !auto.staged, "{auto:?}");
    }
}
