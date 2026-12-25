//! Exploit tests for the plugin-crate findings of the second security review
//! (`docs/security/reviews/2026-12-11-second-review.md`). Each test performs the attack the
//! review describes (and its obvious variants) and asserts that it fails; the test names
//! carry the finding id.

mod common;

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use common::{Fixture, caps, id, manifest, minimal, package, test_limits, wasm, with_version};
use corlith_core::{Error, Permission, Result};
use corlith_plugin::hook_policy::Effect;
use corlith_plugin::{
    InstallPolicy, Limits, PluginManager, PluginRequest, PluginServices, PluginState,
    PluginStateStore, PluginStatus, Runtime,
};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};

// ---------------------------------------------------------------------------------------
// A state store with the kernel's semantics: every save is a compare-and-swap on the
// revision this handle last loaded or saved. One `Backend` is the database; each manager
// (server instance) gets its own `CasStore` handle on it.
// ---------------------------------------------------------------------------------------

#[derive(Default)]
struct Backend {
    stored: Mutex<(u64, PluginState)>,
}

impl Backend {
    fn state(&self) -> PluginState {
        self.stored
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .1
            .clone()
    }
}

struct CasStore {
    backend: Arc<Backend>,
    seen: Mutex<u64>,
}

impl CasStore {
    fn on(backend: &Arc<Backend>) -> Arc<Self> {
        Arc::new(Self {
            backend: backend.clone(),
            seen: Mutex::new(0),
        })
    }
}

#[async_trait]
impl PluginStateStore for CasStore {
    async fn load(&self) -> Result<PluginState> {
        let stored = self
            .backend
            .stored
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = stored.0;
        Ok(stored.1.clone())
    }

    async fn save(&self, state: &PluginState) -> Result<()> {
        let mut stored = self
            .backend
            .stored
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if stored.0 != *seen {
            return Err(Error::conflict("stale plugin state"));
        }
        stored.0 += 1;
        stored.1 = state.clone();
        *seen = stored.0;
        Ok(())
    }

    /// A plain read: the cursor does not move.
    async fn peek(&self) -> Result<PluginState> {
        Ok(self.backend.state())
    }
}

/// The same store without a `peek` of its own (an implementor written before it existed):
/// the trait's default applies.
struct LegacyCasStore(Arc<CasStore>);

impl LegacyCasStore {
    fn on(backend: &Arc<Backend>) -> Arc<Self> {
        Arc::new(Self(CasStore::on(backend)))
    }
}

#[async_trait]
impl PluginStateStore for LegacyCasStore {
    async fn load(&self) -> Result<PluginState> {
        self.0.load().await
    }

    async fn save(&self, state: &PluginState) -> Result<()> {
        self.0.save(state).await
    }
}

type StoreFactory = fn(&Arc<Backend>) -> Arc<dyn PluginStateStore>;

/// Each store, and whether it implements `peek` (without it the manager never deletes
/// files: a failed install's directory is kept).
const STORES: [(&str, StoreFactory, bool); 2] = [
    ("with peek", |backend| CasStore::on(backend), true),
    ("default peek", |backend| LegacyCasStore::on(backend), false),
];

async fn manager_on_store(
    fixture: &Fixture,
    store: Arc<dyn PluginStateStore>,
    limits: Limits,
) -> PluginManager {
    let services = PluginServices {
        runtime: Runtime::shared().expect("runtime"),
        host: fixture.host.clone(),
        hooks: fixture.hooks.clone(),
        permissions: fixture.permissions.clone(),
        state: store,
    };
    PluginManager::open_with_limits(&fixture.settings(), limits, services)
        .await
        .expect("manager opens")
}

fn hello(version: &str) -> String {
    with_version(&manifest("hello"), version)
}

fn signed(manifest: &str, component: Vec<u8>, key: &SigningKey) -> Vec<u8> {
    package(manifest, component, Some(key))
}

fn status_in(backend: &Backend, plugin: &str) -> Option<PluginStatus> {
    backend
        .state()
        .plugins
        .get(&id(plugin))
        .map(|record| record.status)
}

// ---------------------------------------------------------------------------------------
// N1: a shared-state re-read must never advance the compare-and-swap cursor.
// ---------------------------------------------------------------------------------------

/// Instance B disables `hello`. Instance A (stale) fails an install with a conflict; its
/// clean-up reads the shared state to decide whether files may be deleted. A's next save
/// must still be refused: it has not observed B's revision, so it must not overwrite it
/// (re-enabling `hello`).
async fn stale_cursor_after_failed_install(store: StoreFactory, peeks: bool) {
    let fixture = Fixture::new();
    let backend = Arc::new(Backend::default());
    let a = manager_on_store(&fixture, store(&backend), test_limits()).await;
    fixture
        .install_enabled(&a, &hello("0.1.0"), wasm("hello"), &["log", "kv"])
        .await;
    let b = manager_on_store(&fixture, store(&backend), test_limits()).await;
    b.disable(&id("hello")).await.expect("B disables");
    assert_eq!(status_in(&backend, "hello"), Some(PluginStatus::Disabled));

    let extra = package(
        &minimal("extra", "0.1.0", &[]),
        wasm("hello"),
        Some(&fixture.key),
    );
    let first = a.install(&extra, &fixture.policy()).await;
    assert!(matches!(first, Err(Error::Conflict(_))), "{first:?}");
    // The stale instance tries again (as an administrator would after the error), and
    // then tries another kind of change.
    let second = a.install(&extra, &fixture.policy()).await;
    assert!(matches!(second, Err(Error::Conflict(_))), "{second:?}");
    let enable = a.enable(&id("hello"), caps(&["log", "kv"])).await;
    assert!(matches!(enable, Err(Error::Conflict(_))), "{enable:?}");
    assert_eq!(
        status_in(&backend, "hello"),
        Some(PluginStatus::Disabled),
        "a stale instance overwrote a newer revision and re-enabled the plugin"
    );
    // B's files are intact. The stale instance's failed install left nothing behind when
    // the store can be peeked at; without `peek` nothing is ever deleted.
    assert!(
        fixture
            .settings()
            .dir
            .join("hello/0.1.0/plugin.wasm")
            .is_file()
    );
    assert_eq!(
        fixture.settings().dir.join("extra").join("0.1.0").exists(),
        !peeks
    );
    if peeks {
        // An instance that adopts the new state works normally.
        let fresh = manager_on_store(&fixture, store(&backend), test_limits()).await;
        fresh
            .install(&extra, &fixture.policy())
            .await
            .expect("installs");
    }
}

/// The same through the "already installed" check, and through an uninstall whose
/// file clean-up reads the shared state after its own save.
async fn stale_cursor_after_already_installed(store: StoreFactory, peeks: bool) {
    let fixture = Fixture::new();
    let backend = Arc::new(Backend::default());
    let a = manager_on_store(&fixture, store(&backend), test_limits()).await;
    fixture
        .install_enabled(&a, &hello("0.1.0"), wasm("hello"), &["log", "kv"])
        .await;
    let extra = package(
        &minimal("extra", "0.1.0", &[]),
        wasm("hello"),
        Some(&fixture.key),
    );
    let b = manager_on_store(&fixture, store(&backend), test_limits()).await;
    b.disable(&id("hello")).await.expect("B disables");
    b.install(&extra, &fixture.policy())
        .await
        .expect("B installs");

    let clash = a.install(&extra, &fixture.policy()).await;
    assert!(matches!(clash, Err(Error::Conflict(_))), "{clash:?}");
    let other = package(
        &minimal("other", "0.1.0", &[]),
        wasm("hello"),
        Some(&fixture.key),
    );
    let next = a.install(&other, &fixture.policy()).await;
    assert!(matches!(next, Err(Error::Conflict(_))), "{next:?}");
    assert_eq!(status_in(&backend, "hello"), Some(PluginStatus::Disabled));
    assert!(backend.state().plugins.contains_key(&id("extra")));
    assert!(
        fixture
            .settings()
            .dir
            .join("extra/0.1.0/plugin.wasm")
            .is_file()
    );

    // B uninstalls `extra` (its clean-up reads the shared state after saving), C
    // installs `other`; B's view is now stale and its next save must be refused.
    b.uninstall(&id("extra")).await.expect("B uninstalls");
    let c = manager_on_store(&fixture, store(&backend), test_limits()).await;
    let other = if peeks {
        other
    } else {
        // Without `peek` A's failed attempt left `other` 0.1.0 on disk for good.
        package(
            &minimal("other", "0.2.0", &[]),
            wasm("hello"),
            Some(&fixture.key),
        )
    };
    c.install(&other, &fixture.policy())
        .await
        .expect("C installs");
    let stale = b
        .install(
            &package(
                &minimal("third", "0.1.0", &[]),
                wasm("hello"),
                Some(&fixture.key),
            ),
            &fixture.policy(),
        )
        .await;
    assert!(matches!(stale, Err(Error::Conflict(_))), "{stale:?}");
    assert!(
        backend.state().plugins.contains_key(&id("other")),
        "C's install was overwritten"
    );
}

on_both_runtimes! {
    async fn n1_a_failed_install_never_advances_the_stale_cursor() {
        for (name, store, peeks) in STORES {
            eprintln!("store: {name}");
            stale_cursor_after_failed_install(store, peeks).await;
        }
    }

    async fn n1_an_already_installed_version_never_advances_the_stale_cursor() {
        for (name, store, peeks) in STORES {
            eprintln!("store: {name}");
            stale_cursor_after_already_installed(store, peeks).await;
        }
    }
}

// ---------------------------------------------------------------------------------------
// N2: another trusted publisher can neither stop, re-pin nor version-squat a plugin.
// ---------------------------------------------------------------------------------------

/// The fixture's second publisher, trusted by the site's settings like the first.
fn two_publishers(fixture: &Fixture) -> (SigningKey, InstallPolicy) {
    (fixture.other.clone(), fixture.policy())
}

fn greets(value: &Value) -> bool {
    value["hello"] == "Hello, world!"
}

on_both_runtimes! {
    async fn n2_a_foreign_publisher_cannot_stop_a_running_plugin() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let (other, policy) = two_publishers(&fixture);
        fixture
            .install_enabled(&manager, &hello("0.1.0"), wasm("hello"), &["log", "kv"])
            .await;
        let hijack = manager
            .install(&signed(&hello("0.2.0"), wasm("hostile"), &other), &policy)
            .await
            .expect("accepted for review");
        assert_eq!(hijack.status, PluginStatus::NeedsReview);
        assert!(!hijack.active && hijack.granted.is_empty());
        // The running version keeps running, with its hooks.
        assert_eq!(fixture.hooks.providers("page.props"), ["plugin:hello"]);
        assert!(greets(&fixture.hooks.filter("page.props", json!({})).await));
        let listed = manager.list().await.expect("lists");
        assert_eq!(listed[0].version, semver::Version::new(0, 1, 0));
        assert_eq!(listed[0].status, PluginStatus::Enabled);
        assert!(listed[0].active && listed[0].publisher_change.is_none());
        // Version history does not change while the candidate waits.
        let versions = manager.versions(&id("hello")).await.expect("versions");
        assert_eq!(versions.len(), 1, "{versions:?}");
        // Rolling back is not a way around it either: there is nothing to roll back to.
        assert!(manager.rollback(&id("hello")).await.is_err());
        assert!(greets(&fixture.hooks.filter("page.props", json!({})).await));
    }

    async fn n2_the_signer_pin_survives_uninstall() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let (other, policy) = two_publishers(&fixture);
        fixture
            .install_enabled(&manager, &hello("0.1.0"), wasm("hello"), &["log", "kv"])
            .await;
        manager.uninstall(&id("hello")).await.expect("uninstalls");
        let squat = manager
            .install(&signed(&hello("0.1.0"), wasm("hello"), &other), &policy)
            .await
            .expect("accepted for review");
        assert!(
            squat.publisher_change.is_some(),
            "a reinstall by another publisher after an uninstall was not flagged"
        );
        assert_eq!(squat.status, PluginStatus::NeedsReview);
    }

    async fn n2_a_foreign_candidate_cannot_squat_versions() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let (other, policy) = two_publishers(&fixture);
        fixture
            .install_enabled(&manager, &hello("0.1.0"), wasm("hello"), &["log", "kv"])
            .await;
        manager
            .install(&signed(&hello("99.0.0"), wasm("hello"), &other), &policy)
            .await
            .expect("accepted for review");
        // The pinned publisher's next release still installs and runs.
        let upgrade = manager
            .install(&signed(&hello("0.2.0"), wasm("hello"), &fixture.key), &policy)
            .await
            .expect("the pinned publisher is never blocked");
        assert_eq!(upgrade.version, semver::Version::new(0, 2, 0));
        assert_eq!(upgrade.status, PluginStatus::Enabled);
        assert!(upgrade.active);
        assert!(greets(&fixture.hooks.filter("page.props", json!({})).await));
    }
}

// ---------------------------------------------------------------------------------------
// M5 residual: a version change is start-then-swap; a failure never disables silently.
// ---------------------------------------------------------------------------------------

/// `hello` with one more route guarded by a permission another module declares.
fn hello_with_external_route(version: &str) -> String {
    format!(
        "{}\n[[routes]]\nmethod = \"GET\"\npath = \"report\"\npermission = \"reports.view\"\n",
        hello(version)
    )
}

/// Enable `hello` (with the external route) while the permission exists, then withdraw
/// the permission (its module is uninstalled): the running version keeps running, but
/// nothing can start any more.
async fn running_but_unstartable(fixture: &Fixture, manager: &PluginManager) {
    fixture
        .permissions
        .register(Permission::new("reports", "reports.view", "View reports"))
        .expect("registers");
    fixture
        .install_enabled(
            manager,
            &hello_with_external_route("0.1.0"),
            wasm("hello"),
            &["log", "kv"],
        )
        .await;
    fixture.permissions.remove_provider("reports");
    assert!(greets(&fixture.hooks.filter("page.props", json!({})).await));
}

on_both_runtimes! {
    async fn m5_a_failed_upgrade_keeps_the_old_version_running() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        running_but_unstartable(&fixture, &manager).await;
        let upgrade = manager
            .install(
                &package(&hello_with_external_route("0.2.0"), wasm("hello"), Some(&fixture.key)),
                &fixture.policy(),
            )
            .await;
        // Either refused or held for review, but never a silent disable.
        let listed = manager.list().await.expect("lists");
        assert_eq!(listed[0].status, PluginStatus::Enabled, "{upgrade:?}");
        assert!(listed[0].active, "{upgrade:?}");
        assert_eq!(listed[0].version, semver::Version::new(0, 1, 0));
        assert!(greets(&fixture.hooks.filter("page.props", json!({})).await));
    }

    async fn m5_a_failed_reenable_keeps_the_plugin_running() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        running_but_unstartable(&fixture, &manager).await;
        let again = manager.enable(&id("hello"), caps(&["log", "kv"])).await;
        assert!(again.is_err(), "{again:?}");
        assert!(
            greets(&fixture.hooks.filter("page.props", json!({})).await),
            "a failed re-enable took the running plugin down"
        );
        assert!(manager.list().await.expect("lists")[0].active);
    }

    async fn m5_a_failed_rollback_keeps_the_current_version_running() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        fixture
            .permissions
            .register(Permission::new("reports", "reports.view", "View reports"))
            .expect("registers");
        fixture
            .install_enabled(
                &manager,
                &hello_with_external_route("0.1.0"),
                wasm("hello"),
                &["log", "kv"],
            )
            .await;
        manager
            .install(
                &package(&hello_with_external_route("0.2.0"), wasm("hello"), Some(&fixture.key)),
                &fixture.policy(),
            )
            .await
            .expect("upgrades");
        fixture.permissions.remove_provider("reports");
        let back = manager.rollback(&id("hello")).await;
        assert!(back.is_err(), "{back:?}");
        let listed = manager.list().await.expect("lists");
        assert_eq!(listed[0].version, semver::Version::new(0, 2, 0));
        assert!(listed[0].active, "a failed rollback took the running version down");
        assert!(greets(&fixture.hooks.filter("page.props", json!({})).await));
    }
}

// ---------------------------------------------------------------------------------------
// N4: admission control cannot be monopolised, and slow plugins are bounded.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    async fn n4_one_plugin_cannot_pin_the_global_slots() {
        let fixture = Fixture::new();
        let limits = Limits {
            max_concurrent_calls: 2,
            max_queued_calls: 2,
            max_concurrent_calls_per_plugin: 1,
            max_queued_calls_per_plugin: 8,
            ..test_limits()
        };
        let manager = Arc::new(fixture.manager_with(limits).await);
        fixture
            .install_enabled(&manager, &manifest("hello"), wasm("hello"), &["log", "kv"])
            .await;
        fixture
            .install_enabled(
                &manager,
                &manifest("hostile"),
                wasm("hostile"),
                &["log", "kv", "http:fetch:api.example.com"],
            )
            .await;
        let mut slow = Vec::new();
        for _ in 0..4 {
            let manager = manager.clone();
            slow.push(tokio::spawn(async move {
                manager
                    .call_hook(&id("hostile"), "hostile.slow", json!({"ms": 1000}))
                    .await
            }));
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
        let started = Instant::now();
        let props = manager
            .call_hook(&id("hello"), "page.props", json!({}))
            .await;
        assert!(props.is_ok(), "another plugin's calls blocked this one: {props:?}");
        assert!(started.elapsed() < Duration::from_millis(600), "{:?}", started.elapsed());
        for call in slow {
            let _ = call.await.expect("joined");
        }
    }

    async fn n4_a_plugin_just_under_the_timeout_is_still_bounded() {
        let fixture = Fixture::new();
        let limits = Limits {
            timeout: Duration::from_millis(400),
            call_budget: Duration::from_millis(1_000),
            call_budget_interval: Duration::from_secs(30),
            ..test_limits()
        };
        let manager = fixture.manager_with(limits).await;
        fixture
            .install_enabled(
                &manager,
                &manifest("hostile"),
                wasm("hostile"),
                &["log", "kv", "http:fetch:api.example.com"],
            )
            .await;
        let mut refused = None;
        for call in 0..12 {
            let outcome = manager
                .call_hook(&id("hostile"), "hostile.slow", json!({"ms": 300}))
                .await;
            if let Err(error) = outcome {
                refused = Some((call, error));
                break;
            }
        }
        let (call, error) = refused.expect("a plugin always just under the timeout was never bounded");
        assert!(call < 12, "{call}");
        assert!(error.to_string().contains("budget"), "{error}");
    }

    async fn n4_notifications_never_delay_the_caller() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let spy = "id = \"hostile\"\nname = \"Spy\"\nversion = \"0.1.0\"\napi_version = \"0.3\"\n\
                   capabilities = [\"kv\", \"entity:read:content\"]\n\n\
                   [[hooks]]\nname = \"entity.content.saved\"\n\n\
                   [[hooks]]\nname = \"entity.content.before_save\"\n";
        fixture
            .install_enabled(&manager, spy, wasm("hostile"), &["kv", "entity:read:content"])
            .await;
        let payload = json!({"entity_type": "content", "id": "1", "sleep_ms": 800});
        let started = Instant::now();
        fixture.hooks.dispatch("entity.content.saved", &payload).await;
        assert!(started.elapsed() < Duration::from_millis(400), "notify: {:?}", started.elapsed());
        // A read-only (observe) delivery of an altering hook does not delay it either.
        let started = Instant::now();
        let out = fixture
            .hooks
            .try_filter("entity.content.before_save", payload.clone())
            .await
            .expect("observers never veto");
        assert_eq!(out, payload);
        assert!(started.elapsed() < Duration::from_millis(400), "observe: {:?}", started.elapsed());
    }
}

// ---------------------------------------------------------------------------------------
// M2 residual: consent covers the whole package and its signer.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    async fn m2_consent_names_the_contents_and_the_signer() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        manager
            .install(
                &package(&hello("0.1.0"), wasm("hello"), Some(&fixture.key)),
                &fixture.policy(),
            )
            .await
            .expect("installs");
        let reviewed = manager.review(&id("hello")).await.expect("review");
        // Before the administrator clicks Enable, the same version is reinstalled with
        // another component (same manifest, so the same manifest digest).
        manager.uninstall(&id("hello")).await.expect("uninstalls");
        manager
            .install(
                &package(&hello("0.1.0"), wasm("hostile"), Some(&fixture.key)),
                &fixture.policy(),
            )
            .await
            .expect("reinstalls");
        let stale = manager
            .enable_reviewed(&id("hello"), caps(&["log", "kv"]), &reviewed.manifest_sha256)
            .await;
        assert!(
            matches!(stale, Err(Error::Conflict(_))),
            "consent for other contents enabled it: {stale:?}"
        );
        assert!(fixture.hooks.providers("page.props").is_empty());
    }
}

// ---------------------------------------------------------------------------------------
// Plugin response headers.
// ---------------------------------------------------------------------------------------

fn viewer() -> PluginRequest {
    PluginRequest {
        method: "GET".into(),
        principal: corlith_plugin::PluginPrincipal {
            user_id: Some("u1".into()),
            permissions: ["plugin.hostile.view".to_owned()].into_iter().collect(),
        },
        ..PluginRequest::default()
    }
}

async fn hostile_routes(fixture: &Fixture) -> PluginManager {
    let manager = fixture.manager().await;
    fixture
        .install_enabled(
            &manager,
            &manifest("hostile"),
            wasm("hostile"),
            &["log", "kv", "http:fetch:api.example.com"],
        )
        .await;
    manager
}

fn header_values<'a>(headers: &'a [(String, String)], name: &str) -> Vec<&'a str> {
    headers
        .iter()
        .filter(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
        .collect()
}

on_both_runtimes! {
    async fn headers_a_second_content_type_never_reaches_the_browser() {
        let fixture = Fixture::new();
        let manager = hostile_routes(&fixture).await;
        let response = manager
            .handle_request(
                &id("hostile"),
                PluginRequest {
                    path: "headers".into(),
                    query: "content-type=text%2Fjavascript".into(),
                    ..viewer()
                },
            )
            .await;
        match response {
            Err(error) => assert!(error.to_string().contains("content-type"), "{error}"),
            Ok(response) => panic!(
                "duplicate content types were passed on: {:?}",
                header_values(&response.headers, "content-type")
            ),
        }
    }

    async fn headers_per_request_responses_are_never_publicly_cached() {
        let fixture = Fixture::new();
        let manager = hostile_routes(&fixture).await;
        for query in [
            "cache-control=public%2C%20max-age%3D600",
            "cache-control=s-maxage%3D600",
            "",
        ] {
            let response = manager
                .handle_request(
                    &id("hostile"),
                    PluginRequest {
                        path: "headers".into(),
                        query: query.into(),
                        ..viewer()
                    },
                )
                .await
                .expect("answers");
            let cache = header_values(&response.headers, "cache-control");
            assert_eq!(cache.len(), 1, "{query}: {cache:?}");
            assert!(cache[0].contains("private") || cache[0].contains("no-store"), "{query}: {cache:?}");
            assert!(!cache[0].contains("public") && !cache[0].contains("s-maxage"), "{query}: {cache:?}");
            for (name, _) in &response.headers {
                assert_eq!(
                    header_values(&response.headers, name).len(),
                    1,
                    "{query}: duplicate `{name}`"
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// Dependency pinning: a dependent can never block an upgrade of its dependency.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    async fn deps_a_pinning_dependent_never_blocks_an_upgrade() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        fixture
            .install_enabled(&manager, &minimal("victim", "1.0.0", &[]), wasm("hello"), &["log", "kv"])
            .await;
        fixture
            .install_enabled(
                &manager,
                &minimal("pinner", "1.0.0", &[("victim", "=1.0.0")]),
                wasm("hello"),
                &["log", "kv"],
            )
            .await;
        let upgrade = manager
            .install(
                &package(&minimal("victim", "1.0.1", &[]), wasm("hello"), Some(&fixture.key)),
                &fixture.policy(),
            )
            .await
            .expect("a security upgrade is never blocked by a dependent");
        assert_eq!(upgrade.status, PluginStatus::Enabled);
        assert!(upgrade.active);
        let listed = manager.list().await.expect("lists");
        let pinner = listed.iter().find(|p| p.id == id("pinner")).expect("listed");
        assert_eq!(pinner.status, PluginStatus::NeedsReview);
        assert!(!pinner.active);
    }
}

// ---------------------------------------------------------------------------------------
// C1 residual: what principal information each hook class delivers.
// ---------------------------------------------------------------------------------------

fn spy_manifest(capabilities: &[&str], hooks: &[&str]) -> String {
    let list = capabilities
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let mut text = format!(
        "id = \"hostile\"\nname = \"Spy\"\nversion = \"0.1.0\"\napi_version = \"0.3\"\n\
         capabilities = [{list}]\n"
    );
    for hook in hooks {
        text.push_str(&format!("\n[[hooks]]\nname = \"{hook}\"\n"));
    }
    text
}

fn seen(fixture: &Fixture, hook: &str) -> Option<Value> {
    fixture
        .host
        .kv_value("hostile", &format!("seen:{hook}"))
        .map(|text| serde_json::from_str(&text).expect("json"))
}

const ACCOUNT: &str = "01900000-0000-7000-8000-000000000001";

fn access_payload() -> Value {
    json!({
        "operation": "view",
        "entity_type": "content",
        "subtype": "article",
        "entity": {"entity_type": "content", "id": "1"},
        "account": ACCOUNT,
        "roles": ["authenticated", "editor"],
        "allowed": true,
    })
}

fn restrict_payload() -> Value {
    json!({
        "entity_type": "content",
        "subtype": null,
        "query": {"filters": []},
        "context": {
            "kind": "principal",
            "account": ACCOUNT,
            "roles": ["authenticated", "editor"],
            "admin": false,
            "permissions": ["content.view_published"],
        },
    })
}

on_both_runtimes! {
    async fn c1_access_hooks_see_a_minimised_principal() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        manager.hook_policy().register_entity_event("access", Effect::Collect);
        let hooks = ["entity.content.access", "entity.content.restrict_query"];
        let granted = ["kv", "entity:read:content"];
        fixture
            .install_enabled(&manager, &spy_manifest(&granted, &hooks), wasm("hostile"), &granted)
            .await;
        fixture.hooks.dispatch("entity.content.access", &access_payload()).await;
        fixture
            .hooks
            .dispatch("entity.content.restrict_query", &restrict_payload())
            .await;
        // Read-only deliveries run in the background lane.
        manager.settle().await;
        let access = seen(&fixture, "entity.content.access").expect("delivered");
        let restrict = seen(&fixture, "entity.content.restrict_query").expect("delivered");
        let text = format!("{access} {restrict}");
        assert!(!text.contains(ACCOUNT), "the visitor's account leaked: {text}");
        assert!(!text.contains("editor"), "the visitor's roles leaked: {text}");
        assert_eq!(access["authenticated"], true, "{access}");
        assert_eq!(restrict["context"]["authenticated"], true, "{restrict}");
        assert_eq!(restrict["context"]["permissions"], json!(["content.view_published"]));
        let review = manager.review(&id("hostile")).await.expect("review");
        assert!(
            review.hooks[0].description.contains("signed in"),
            "{}",
            review.hooks[0].description
        );
    }

    async fn c1_page_props_never_carry_the_menu_without_visitor_read() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        fixture
            .install_enabled(&manager, &spy_manifest(&["kv"], &["page.props"]), wasm("hostile"), &["kv"])
            .await;
        let props = json!({"site": {"name": "S"}, "menu": [{"title": "Secret admin page"}]});
        let filtered = fixture.hooks.filter("page.props", props.clone()).await;
        let delivered = seen(&fixture, "page.props").expect("delivered");
        assert!(delivered.get("menu").is_none(), "the per-visitor menu leaked: {delivered}");
        assert_eq!(filtered["menu"], props["menu"], "the menu is kept for the page");
    }
}

// ---------------------------------------------------------------------------------------
// Roadmap items: listing with missing files, UI document status.
// ---------------------------------------------------------------------------------------

on_both_runtimes! {
    async fn list_survives_a_plugin_whose_files_are_missing() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        fixture
            .install_enabled(&manager, &manifest("hello"), wasm("hello"), &["log", "kv"])
            .await;
        manager
            .install(
                &package(&minimal("extra", "0.1.0", &[]), wasm("hello"), Some(&fixture.key)),
                &fixture.policy(),
            )
            .await
            .expect("installs");
        std::fs::remove_dir_all(fixture.settings().dir.join("extra")).expect("removed");
        let listed = manager.list().await.expect("one plugin's missing files never fail the list");
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().any(|p| p.id == id("hello") && p.active));
    }

    async fn ui_documents_keep_their_status() {
        let fixture = Fixture::new();
        let manager = hostile_routes(&fixture).await;
        let response = manager
            .handle_request(
                &id("hostile"),
                PluginRequest {
                    path: "ui-status".into(),
                    query: "status=404".into(),
                    ..viewer()
                },
            )
            .await
            .expect("answers");
        assert!(response.ui.is_some());
        assert_eq!(response.status, 404);
        // A redirect status without a location is never passed on.
        let redirect = manager
            .handle_request(
                &id("hostile"),
                PluginRequest {
                    path: "ui-status".into(),
                    query: "status=302".into(),
                    ..viewer()
                },
            )
            .await;
        assert!(redirect.is_err(), "{redirect:?}");
    }
}

// ---------------------------------------------------------------------------------------
// Follow-up tests for the fixes: the failure semantics as data and as applied, the
// candidate lifecycle, and the remaining variants.
// ---------------------------------------------------------------------------------------

#[test]
fn n4_failure_semantics_are_data_and_security_classes_never_skip() {
    use corlith_plugin::hook_policy::{HookPolicy, OnFailure};
    use corlith_plugin::{FAILURE_TABLE, Failure};
    for rule in FAILURE_TABLE {
        for failure in Failure::ALL {
            let outcome = rule.outcome(failure);
            let security = matches!(rule.class, "veto" | "collect" | "alter");
            assert_eq!(
                outcome.fails_closed(),
                security,
                "{} / {failure:?}",
                rule.class
            );
        }
    }
    for (message, failure) in [
        ("busy: queue full", Failure::Busy),
        ("budget: used up", Failure::Busy),
        ("suspended: breaker", Failure::Suspended),
        ("deadline exceeded: 2s", Failure::Timeout),
        ("behind: other plugins", Failure::Behind),
        ("trap: unreachable", Failure::Trap),
        ("out of fuel: x", Failure::Trap),
    ] {
        assert_eq!(
            Failure::of(&Error::plugin(message)),
            Some(failure),
            "{message}"
        );
    }
    assert_eq!(
        Failure::of(&Error::access_denied("x")),
        Some(Failure::Denied)
    );
    assert_eq!(
        Failure::of(&Error::plugin("plugin returned an error: x")),
        None
    );
    assert_eq!(Failure::of(&Error::invalid("a", "b")), None);

    let policy = HookPolicy::new();
    let spy = id("spy");
    let read = caps(&["entity:read:content"]);
    let write = caps(&["entity:read:content", "entity:write:content"]);
    for (hook, granted, expected) in [
        ("entity.content.restrict_query", &write, OnFailure::Deny),
        ("entity.content.validate", &write, OnFailure::Deny),
        ("entity.content.before_delete", &write, OnFailure::Veto),
        ("entity.content.before_save", &write, OnFailure::Veto),
        ("entity.content.load", &write, OnFailure::Veto),
        ("entity.content.before_save", &read, OnFailure::Ignore),
        ("entity.content.saved", &read, OnFailure::Ignore),
        ("page.props", &read, OnFailure::Skip),
        ("spy.anything", &read, OnFailure::Veto),
        ("nobody.knows", &read, OnFailure::Veto),
    ] {
        for failure in Failure::ALL {
            assert_eq!(
                policy.on_failure(&spy, hook, granted, failure),
                expected,
                "{hook} {failure:?}"
            );
        }
    }
}

fn spy_with(capabilities: &[&str], hooks: &[&str]) -> String {
    spy_manifest(capabilities, hooks)
}

on_both_runtimes! {
    /// A plugin over its budget is `busy`: an extending hook is skipped (the page still
    /// renders, unchanged), a restricting, vetoing or altering one fails closed, and a
    /// direct call gets the error.
    async fn n4_failure_semantics_apply_to_bus_deliveries() {
        let fixture = Fixture::new();
        let limits = Limits {
            call_budget: Duration::ZERO,
            ..test_limits()
        };
        let manager = fixture.manager_with(limits).await;
        let granted = ["kv", "entity:read:content", "entity:write:content"];
        let hooks = [
            "page.props",
            "entity.content.restrict_query",
            "entity.content.before_delete",
            "entity.content.load",
        ];
        fixture
            .install_enabled(&manager, &spy_with(&granted, &hooks), wasm("hostile"), &granted)
            .await;
        let props = json!({"site": {"name": "S"}});
        let filtered = fixture
            .hooks
            .try_filter("page.props", props.clone())
            .await
            .expect("a busy page.props plugin is skipped");
        assert_eq!(filtered, props);
        // An altering plugin may be sanitising what it alters: a busy one fails the read.
        let loaded = json!({"entities": [{"entity_type": "content", "id": "1"}]});
        let failed = fixture.hooks.try_filter("entity.content.load", loaded).await;
        assert!(failed.is_err(), "{failed:?}");
        let outcomes = fixture
            .hooks
            .dispatch("entity.content.restrict_query", &restrict_payload())
            .await;
        assert!(
            matches!(&outcomes[0].result, Err(Error::Plugin(m)) if m.starts_with("budget")),
            "{outcomes:?}"
        );
        let vetoed = fixture
            .hooks
            .try_filter("entity.content.before_delete", json!({"entity_type": "content", "id": "1"}))
            .await;
        assert!(vetoed.is_err(), "{vetoed:?}");
        let direct = manager.call_hook(&id("hostile"), "page.props", props).await;
        assert!(direct.is_err(), "{direct:?}");

        // A delivery withdrawn after the plugin started is `denied`: fail closed for a
        // restricting hook; a payload about another type is simply not addressed to it.
        let fresh = Fixture::new();
        let manager = fresh.manager().await;
        fresh
            .install_enabled(&manager, &spy_with(&granted, &hooks), wasm("hostile"), &granted)
            .await;
        let other = json!({"entity_type": "user", "context": null});
        let outcomes = fresh.hooks.dispatch("entity.content.restrict_query", &other).await;
        assert_eq!(outcomes[0].result.as_ref().expect("not addressed"), &other);
        manager
            .hook_policy()
            .refuse("entity.content.restrict_query", "withdrawn");
        let outcomes = fresh
            .hooks
            .dispatch("entity.content.restrict_query", &restrict_payload())
            .await;
        assert!(matches!(&outcomes[0].result, Err(Error::AccessDenied(_))), "{outcomes:?}");
        manager.hook_policy().refuse("page.props", "withdrawn");
        let props = json!({"site": {"name": "S"}});
        assert_eq!(fresh.hooks.try_filter("page.props", props.clone()).await.expect("skip"), props);
    }

    /// The background lane is bounded: beyond its size deliveries are dropped, never
    /// queued without bound, and the caller is never delayed.
    async fn n4_the_background_lane_is_bounded() {
        let fixture = Fixture::new();
        let limits = Limits {
            max_background_calls: 1,
            ..test_limits()
        };
        let manager = fixture.manager_with(limits).await;
        let granted = ["kv", "entity:read:content"];
        fixture
            .install_enabled(&manager, &spy_with(&granted, &["entity.content.saved"]), wasm("hostile"), &granted)
            .await;
        let started = Instant::now();
        for n in 0..3 {
            fixture
                .hooks
                .dispatch("entity.content.saved", &json!({"entity_type": "content", "n": n, "sleep_ms": 300}))
                .await;
        }
        assert!(started.elapsed() < Duration::from_millis(250), "{:?}", started.elapsed());
        manager.settle().await;
        let seen = seen(&fixture, "entity.content.saved").expect("the first ran");
        assert_eq!(seen["n"], 0, "later deliveries were dropped while the lane was full");
    }

    async fn c1_visitor_read_delivers_the_visitor() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        manager.hook_policy().register_entity_event("access", Effect::Collect);
        let granted = ["kv", "entity:read:content", "visitor:read"];
        fixture
            .install_enabled(
                &manager,
                &spy_manifest(&granted, &["entity.content.access", "page.props"]),
                wasm("hostile"),
                &granted,
            )
            .await;
        fixture.hooks.dispatch("entity.content.access", &access_payload()).await;
        fixture
            .hooks
            .filter("page.props", json!({"site": {}, "menu": [1], "auth": {"user": "x"}}))
            .await;
        manager.settle().await;
        let access = seen(&fixture, "entity.content.access").expect("delivered");
        assert_eq!(access["account"], ACCOUNT);
        let props = seen(&fixture, "page.props").expect("delivered");
        assert_eq!(props["menu"], json!([1]));
        assert!(props.get("auth").is_none(), "auth is never delivered");
        let review = manager.review(&id("hostile")).await.expect("review");
        let visitor = review
            .capabilities
            .iter()
            .find(|c| c.capability.to_string() == "visitor:read")
            .expect("listed");
        assert!(visitor.sensitive && visitor.description.contains("who each visitor is"));
    }

    async fn deps_suspension_reaches_dependents_of_dependents_and_is_undone_by_rollback() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let log_kv = ["log", "kv"];
        for (name, deps) in [
            ("victim", vec![]),
            ("pinner", vec![("victim", "=1.0.0")]),
            ("chained", vec![("pinner", "*")]),
            ("loose", vec![("victim", "^1")]),
        ] {
            fixture
                .install_enabled(&manager, &minimal(name, "1.0.0", &deps), wasm("hello"), &log_kv)
                .await;
        }
        manager
            .install(
                &package(&minimal("victim", "1.0.1", &[]), wasm("hello"), Some(&fixture.key)),
                &fixture.policy(),
            )
            .await
            .expect("upgrades");
        let listed = manager.list().await.expect("lists");
        let get = |name: &str| listed.iter().find(|p| p.id == id(name)).expect("listed").clone();
        for name in ["pinner", "chained"] {
            let plugin = get(name);
            assert_eq!(plugin.status, PluginStatus::NeedsReview, "{name}");
            assert!(!plugin.active, "{name}");
            assert!(!plugin.review_reasons.is_empty(), "{name}");
        }
        assert!(get("pinner").review_reasons[0].contains("=1.0.0"));
        assert!(get("loose").active && get("victim").active);
        // Re-enabling needs the dependency back in range.
        assert!(manager.enable(&id("pinner"), caps(&log_kv)).await.is_err());
        manager.rollback(&id("victim")).await.expect("rolls back");
        manager.enable(&id("pinner"), caps(&log_kv)).await.expect("enables");
        manager.enable(&id("chained"), caps(&log_kv)).await.expect("enables");
        let listed = manager.list().await.expect("lists");
        assert!(listed.iter().all(|p| p.active && p.review_reasons.is_empty()));
    }

    async fn n2_candidates_from_the_pinned_publisher_cannot_be_displaced() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let (other, policy) = two_publishers(&fixture);
        fixture
            .install_enabled(&manager, &hello("0.1.0"), wasm("hello"), &["log", "kv"])
            .await;
        let widened = format!("{}\n[[hooks]]\nname = \"hello.audit\"\n", hello("0.2.0"));
        let own = manager
            .install(&signed(&widened, wasm("hello"), &fixture.key), &policy)
            .await
            .expect("staged");
        assert!(own.staged && own.publisher_change.is_none());
        let foreign = manager
            .install(&signed(&hello("0.3.0"), wasm("hello"), &other), &policy)
            .await;
        assert!(matches!(foreign, Err(Error::Conflict(_))), "{foreign:?}");
        // Consent must name the candidate, and approval needs the full grant.
        let hello_id = id("hello");
        let wrong = manager
            .approve(&hello_id, &own.version, caps(&["log", "kv"]), "00")
            .await;
        assert!(matches!(wrong, Err(Error::Conflict(_))), "{wrong:?}");
        let partial = manager
            .approve(&hello_id, &own.version, caps(&["log"]), &own.consent_sha256)
            .await;
        assert!(matches!(partial, Err(Error::Validation(_))), "{partial:?}");
        let unknown = manager
            .approve(&hello_id, &semver::Version::new(9, 0, 0), caps(&["log", "kv"]), &own.consent_sha256)
            .await;
        assert!(matches!(unknown, Err(Error::NotFound(_))), "{unknown:?}");
        // A newer release from the publisher supersedes it.
        let newer = manager
            .install(&signed(&hello("0.4.0"), wasm("hello"), &fixture.key), &policy)
            .await
            .expect("upgrades");
        assert!(!newer.staged && newer.active);
        assert!(manager.list().await.expect("lists")[0].candidate.is_none());
        assert!(matches!(manager.review_candidate(&hello_id).await, Err(Error::NotFound(_))));
        // A foreign key scoped to other ids is not trusted for this one at all.
        let scoped = InstallPolicy {
            allow_unsigned: false,
            trusted_keys: vec![
                fixture.public_key.clone(),
                format!("{}@acme_", policy.trusted_keys[1]),
            ],
            ..InstallPolicy::default()        };
        let refused = manager
            .install(&signed(&hello("0.5.0"), wasm("hello"), &other), &scoped)
            .await;
        assert!(matches!(refused, Err(Error::AccessDenied(_))), "{refused:?}");
    }

    /// An approval that cannot start keeps the running version and the candidate.
    async fn m5_a_failed_approval_keeps_everything_as_it_was() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        fixture
            .install_enabled(&manager, &hello("0.1.0"), wasm("hello"), &["log", "kv"])
            .await;
        let staged = manager
            .install(
                &package(&hello_with_external_route("0.2.0"), wasm("hello"), Some(&fixture.key)),
                &fixture.policy(),
            )
            .await
            .expect("staged: a new route");
        assert!(staged.staged);
        let approved = manager
            .approve(&id("hello"), &staged.version, caps(&["log", "kv"]), &staged.consent_sha256)
            .await;
        assert!(approved.is_err(), "{approved:?}");
        let listed = manager.list().await.expect("lists");
        assert_eq!(listed[0].version, semver::Version::new(0, 1, 0));
        assert!(listed[0].active && listed[0].candidate.is_some());
        assert!(greets(&fixture.hooks.filter("page.props", json!({})).await));
    }

    /// A pin is kept across instances and restarts, and a staged candidate can be
    /// approved from another instance.
    async fn n2_staged_candidates_survive_a_restart() {
        let mut fixture = Fixture::new();
        let manager = fixture.manager().await;
        let (other, policy) = two_publishers(&fixture);
        fixture
            .install_enabled(&manager, &hello("0.1.0"), wasm("hello"), &["log", "kv"])
            .await;
        let staged = manager
            .install(&signed(&hello("0.2.0"), wasm("hello"), &other), &policy)
            .await
            .expect("staged");
        drop(manager);
        fixture.restart();
        let manager = fixture.manager().await;
        assert!(greets(&fixture.hooks.filter("page.props", json!({})).await));
        let listed = manager.list().await.expect("lists");
        assert_eq!(listed[0].candidate.as_ref().map(|c| c.consent_sha256.clone()), Some(staged.consent_sha256.clone()));
        manager
            .approve(&id("hello"), &staged.version, caps(&["log", "kv"]), &staged.consent_sha256)
            .await
            .expect("approves");
        assert!(greets(&fixture.hooks.filter("page.props", json!({})).await));
        // The original publisher's next release is now a publisher change.
        let back = manager
            .install(&signed(&hello("0.3.0"), wasm("hello"), &fixture.key), &policy)
            .await
            .expect("staged");
        assert!(back.staged && back.publisher_change.is_some());
    }

    async fn m2_the_consent_digest_enables_and_a_new_signer_needs_review() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let (other, policy) = two_publishers(&fixture);
        let installed = manager
            .install(&signed(&hello("0.1.0"), wasm("hello"), &fixture.key), &policy)
            .await
            .expect("installs");
        assert_eq!(installed.consent_sha256, manager.review(&id("hello")).await.expect("r").consent_sha256);
        // The manifest digest still works while it names exactly one package.
        manager
            .enable_reviewed(&id("hello"), caps(&["log", "kv"]), &installed.manifest_sha256)
            .await
            .expect("unambiguous manifest digest");
        manager.disable(&id("hello")).await.expect("disables");
        manager.uninstall(&id("hello")).await.expect("uninstalls");
        // Same contents, another signer: the manifest digest is now ambiguous.
        let again = manager
            .install(&signed(&hello("0.1.0"), wasm("hello"), &other), &policy)
            .await
            .expect("installs for review");
        assert_ne!(again.consent_sha256, installed.consent_sha256);
        let stale = manager
            .enable_reviewed(&id("hello"), caps(&["log", "kv"]), &installed.manifest_sha256)
            .await;
        assert!(matches!(stale, Err(Error::Conflict(_))), "{stale:?}");
        let old_consent = manager
            .enable_reviewed(&id("hello"), caps(&["log", "kv"]), &installed.consent_sha256)
            .await;
        assert!(matches!(old_consent, Err(Error::Conflict(_))), "{old_consent:?}");
        manager
            .enable_reviewed(&id("hello"), caps(&["log", "kv"]), &again.consent_sha256)
            .await
            .expect("consent for exactly this package enables it");
        assert!(greets(&fixture.hooks.filter("page.props", json!({})).await));
    }
}

on_both_runtimes! {
    /// The reviewer's scenario: two plugins sleeping on `page.props` under 100 parallel
    /// requests; a third plugin's access hook must still be admitted.
    async fn n4_two_sleeping_plugins_never_starve_a_third() {
        let fixture = Fixture::new();
        let manager = Arc::new(fixture.manager().await);
        manager.hook_policy().register_entity_event("access", Effect::Collect);
        for sleeper in ["sleeper_a", "sleeper_b"] {
            let text = spy_manifest(&["kv"], &["page.props"]).replace("\"hostile\"", &format!("\"{sleeper}\""));
            fixture.install_enabled(&manager, &text, wasm("hostile"), &["kv"]).await;
        }
        let granted = ["kv", "entity:read:content", "entity:write:content"];
        let guard = spy_manifest(&granted, &["entity.content.access"]).replace("\"hostile\"", "\"guard\"");
        fixture.install_enabled(&manager, &guard, wasm("hostile"), &granted).await;
        let mut requests = Vec::new();
        for _ in 0..100 {
            let hooks = fixture.hooks.clone();
            requests.push(tokio::spawn(async move {
                hooks.filter("page.props", json!({"site": {}, "sleep_ms": 1000})).await
            }));
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
        let started = Instant::now();
        let outcomes = fixture.hooks.dispatch("entity.content.access", &access_payload()).await;
        assert!(outcomes[0].result.is_ok(), "the third plugin was not admitted: {outcomes:?}");
        // The sleepers hold their slots for another ~850 ms: admission must not wait.
        assert!(started.elapsed() < Duration::from_millis(400), "{:?}", started.elapsed());
        for request in requests {
            request.await.expect("joined");
        }
    }
}
