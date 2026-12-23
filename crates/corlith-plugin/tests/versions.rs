//! Versions side by side: rollback and activation, retention, package dependencies,
//! interface versions (a guest built against the frozen previous interface next to current
//! ones) and the compile-cache anchors kept in the state store. Every test runs on a
//! current-thread and a multi-thread runtime.

mod common;

use std::sync::Arc;

use common::{
    Fixture, caps, id, manifest, minimal, package, test_limits, wasm, with_capabilities,
    with_version,
};
use corlith_core::Error;
use corlith_plugin::{PluginManager, PluginPrincipal, PluginRequest, PluginStatus, Runtime};
use serde_json::json;

fn versions_of(list: &[corlith_plugin::InstalledVersion]) -> Vec<String> {
    list.iter().map(|v| v.version.to_string()).collect()
}

async fn install(fixture: &Fixture, manager: &PluginManager, manifest: &str, guest: &str) {
    let bytes = package(manifest, wasm(guest), Some(&fixture.key));
    manager
        .install(&bytes, &fixture.policy())
        .await
        .unwrap_or_else(|error| panic!("installs: {error}"));
}

fn conflict_mentions(result: corlith_core::Result<impl std::fmt::Debug>, needles: &[&str]) {
    match result {
        Err(Error::Conflict(message)) => {
            for needle in needles {
                assert!(message.contains(needle), "{message:?} lacks {needle:?}");
            }
        }
        other => panic!("expected a conflict mentioning {needles:?}, got {other:?}"),
    }
}

fn viewer(permission: &str) -> PluginPrincipal {
    PluginPrincipal {
        user_id: Some("u".into()),
        permissions: [permission.to_owned()].into(),
    }
}

on_both_runtimes! {
    async fn rollback_and_activation_move_between_installed_versions() {
        let mut fixture = Fixture::new();
        let manager = fixture.manager().await;
        let hello = id("hello");
        let base = manifest("hello");
        fixture
            .install_enabled(&manager, &base, wasm("hello"), &["log", "kv"])
            .await;
        conflict_mentions(manager.rollback(&hello).await, &["no previous version"]);
        install(&fixture, &manager, &with_version(&base, "0.2.0"), "hello").await;

        let listed = manager.versions(&hello).await.expect("versions");
        assert_eq!(versions_of(&listed), ["0.1.0", "0.2.0"]);
        assert!(listed[0].previous && !listed[0].current);
        assert!(listed[1].current && !listed[1].previous);

        // Roll back: the previous version runs again with its (same) grant.
        let rolled = manager.rollback(&hello).await.expect("rolls back");
        assert_eq!(rolled.version, semver::Version::new(0, 1, 0));
        assert_eq!(rolled.status, PluginStatus::Enabled);
        assert!(rolled.active);
        assert_eq!(fixture.hooks.providers("page.props"), ["plugin:hello"]);
        let props = fixture.hooks.filter("page.props", json!({})).await;
        assert_eq!(props["hello"], "Hello, world!");
        let listed = manager.versions(&hello).await.expect("versions");
        assert!(listed[1].previous, "0.2.0 is now the previous version");

        // Rolling back again returns to where we started; activating the current one is a
        // no-op; unknown versions are not found.
        let forward = manager.rollback(&hello).await.expect("rolls forward");
        assert_eq!(forward.version, semver::Version::new(0, 2, 0));
        let same = manager
            .activate(&hello, &semver::Version::new(0, 2, 0))
            .await
            .expect("no-op");
        assert_eq!(same.version, semver::Version::new(0, 2, 0));
        let missing = manager
            .activate(&hello, &semver::Version::new(9, 9, 9))
            .await;
        assert!(
            matches!(&missing, Err(Error::NotFound(m)) if m.contains("0.1.0, 0.2.0")),
            "{missing:?}"
        );
        assert!(matches!(
            manager.versions(&id("nobody")).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            manager.rollback(&id("nobody")).await,
            Err(Error::NotFound(_))
        ));
        manager
            .activate(&hello, &semver::Version::new(0, 1, 0))
            .await
            .expect("activates");

        // Installing never goes backwards, even below a retained version that is not
        // active: the explicit activation above is the only way back.
        for version in ["0.1.5", "0.2.0", "0.1.0"] {
            let old = package(&with_version(&base, version), wasm("hello"), Some(&fixture.key));
            conflict_mentions(
                manager.install(&old, &fixture.policy()).await,
                &["0.2.0 is installed", "activate"],
            );
        }

        // Everything survives a restart.
        drop(manager);
        fixture.restart();
        let manager = fixture.manager().await;
        let listed = manager.list().await.expect("lists");
        assert_eq!(listed[0].version, semver::Version::new(0, 1, 0));
        assert!(listed[0].active);
        let versions = manager.versions(&hello).await.expect("versions");
        assert_eq!(versions_of(&versions), ["0.1.0", "0.2.0"]);
        assert!(versions[1].previous);
    }

    async fn rollback_needs_review_unless_the_old_grant_is_a_subset_of_todays() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let hello = id("hello");
        let wide = with_capabilities(&manifest("hello"), &["log", "kv", "http:fetch:api.example.com"]);
        fixture
            .install_enabled(&manager, &wide, wasm("hello"), &["log", "kv", "http:fetch:api.example.com"])
            .await;
        // 0.2.0 drops the fetch capability: fewer capabilities, still enabled.
        let narrow = with_capabilities(&with_version(&manifest("hello"), "0.2.0"), &["log", "kv"]);
        install(&fixture, &manager, &narrow, "hello").await;
        let listed = manager.list().await.expect("lists");
        assert_eq!(listed[0].status, PluginStatus::Enabled);
        assert_eq!(listed[0].granted, caps(&["log", "kv"]));

        // 0.1.0 had `http:fetch` granted, which is not granted now: rolling back to it
        // stages it for review; 0.2.0 keeps running.
        let rolled = manager.rollback(&hello).await.expect("rolls back");
        assert_eq!(rolled.version, semver::Version::new(0, 1, 0));
        assert_eq!(rolled.status, PluginStatus::NeedsReview);
        assert!(rolled.staged && !rolled.active);
        assert_eq!(fixture.hooks.providers("page.props"), ["plugin:hello"]);
        assert_eq!(manager.list().await.expect("lists")[0].version, semver::Version::new(0, 2, 0));
        // Approving it with the grant brings it back.
        manager
            .approve(
                &hello,
                &rolled.version,
                caps(&["log", "kv", "http:fetch:api.example.com"]),
                &rolled.consent_sha256,
            )
            .await
            .expect("approves");
        assert_eq!(fixture.hooks.providers("page.props"), ["plugin:hello"]);
        assert_eq!(manager.list().await.expect("lists")[0].version, semver::Version::new(0, 1, 0));

        // Going forward again: 0.2.0's grant {log, kv} is a subset of today's: no review.
        let forward = manager.rollback(&hello).await.expect("forward");
        assert_eq!(forward.status, PluginStatus::Enabled);
        assert!(!forward.staged);
        assert_eq!(forward.granted, caps(&["log", "kv"]));

        // A version that declares a hook the active one does not also needs review, even
        // with the same capabilities.
        let hookless = with_version(&manifest("hello"), "0.3.0")
            .replace("[[hooks]]\nname = \"page.props\"\npriority = 10\n", "");
        assert!(!hookless.contains("page.props"));
        install(&fixture, &manager, &hookless, "hello").await;
        assert!(fixture.hooks.providers("page.props").is_empty());
        let back = manager.rollback(&hello).await.expect("rolls back");
        assert_eq!(back.version, semver::Version::new(0, 2, 0));
        assert_eq!(back.status, PluginStatus::NeedsReview);
        assert!(back.staged);
        let listed = manager.list().await.expect("lists");
        assert_eq!(listed[0].version, semver::Version::new(0, 3, 0));
        assert!(listed[0].active);
        // Rejecting it leaves the version history as it was (0.2.0 stays installed).
        manager.reject(&hello).await.expect("rejects");
        assert_eq!(
            versions_of(&manager.versions(&hello).await.expect("versions")),
            ["0.1.0", "0.2.0", "0.3.0"]
        );
        assert!(fixture.settings().dir.join("hello/0.2.0/plugin.wasm").is_file());

        // An upgrade that needs review never stops the version that runs; rejecting it
        // leaves no trace.
        let greedy = with_capabilities(
            &with_version(&manifest("hello"), "0.4.0"),
            &["log", "kv", "entity:read:content"],
        );
        install(&fixture, &manager, &greedy, "hello").await;
        let listed = manager.list().await.expect("lists");
        assert_eq!(listed[0].status, PluginStatus::Enabled);
        assert_eq!(listed[0].version, semver::Version::new(0, 3, 0));
        assert!(listed[0].active);
        assert_eq!(
            listed[0].candidate.as_ref().map(|c| c.version.clone()),
            Some(semver::Version::new(0, 4, 0))
        );
        manager.reject(&hello).await.expect("rejects");
        assert!(matches!(manager.reject(&hello).await, Err(Error::NotFound(_))));
        assert_eq!(
            versions_of(&manager.versions(&hello).await.expect("versions")),
            ["0.1.0", "0.2.0", "0.3.0"]
        );
        let leftovers: Vec<_> = std::fs::read_dir(fixture.settings().dir.join("hello"))
            .expect("dir")
            .map(|entry| entry.expect("entry").file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with('.'))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        assert!(manager.list().await.expect("lists")[0].candidate.is_none());
    }

    async fn retention_keeps_the_newest_and_never_the_active_or_previous_version() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await.with_retained_versions(2);
        let hello = id("hello");
        let base = manifest("hello");
        fixture
            .install_enabled(&manager, &base, wasm("hello"), &["log", "kv"])
            .await;
        for version in ["0.2.0", "0.3.0", "0.4.0"] {
            install(&fixture, &manager, &with_version(&base, version), "hello").await;
        }
        let dir = fixture.settings().dir.join("hello");
        let on_disk = || {
            let mut names: Vec<String> = std::fs::read_dir(&dir)
                .expect("dir")
                .map(|entry| entry.expect("entry").file_name().into_string().expect("utf-8"))
                .collect();
            names.sort();
            names
        };
        assert_eq!(versions_of(&manager.versions(&hello).await.expect("v")), ["0.3.0", "0.4.0"]);
        assert_eq!(on_disk(), ["0.3.0", "0.4.0"]);

        // After a rollback the previous-active version (0.4.0) is kept even though it is
        // not among the newest two once 0.5.0 arrives... and so is the active one.
        manager.rollback(&hello).await.expect("rolls back");
        install(&fixture, &manager, &with_version(&base, "0.5.0"), "hello").await;
        let listed = manager.versions(&hello).await.expect("versions");
        assert_eq!(versions_of(&listed), ["0.3.0", "0.4.0", "0.5.0"]);
        assert!(listed[0].previous, "0.3.0 was active before 0.5.0");
        assert!(listed[2].current);
        assert_eq!(on_disk(), ["0.3.0", "0.4.0", "0.5.0"]);
        install(&fixture, &manager, &with_version(&base, "0.6.0"), "hello").await;
        assert_eq!(on_disk(), ["0.5.0", "0.6.0"]);
        // Retention of zero is treated as one: the active version always stays.
        let manager = manager.with_retained_versions(0);
        install(&fixture, &manager, &with_version(&base, "0.7.0"), "hello").await;
        assert_eq!(on_disk(), ["0.6.0", "0.7.0"]);
    }

    async fn dependencies_gate_every_lifecycle_change() {
        let mut fixture = Fixture::new();
        let manager = fixture.manager().await;
        let (base, app, old) = (id("base"), id("app"), id("old"));
        install(&fixture, &manager, &minimal("base", "1.4.0", &[]), "hello").await;
        install(&fixture, &manager, &minimal("app", "1.0.0", &[("base", "^1.2")]), "hello").await;
        install(&fixture, &manager, &minimal("old", "1.0.0", &[("base", "^2")]), "hello").await;
        let log_kv = || caps(&["log", "kv"]);

        conflict_mentions(manager.enable(&app, log_kv()).await, &["`base`", "not enabled"]);
        manager.enable(&base, log_kv()).await.expect("base enables");
        manager.enable(&app, log_kv()).await.expect("app enables");
        conflict_mentions(manager.enable(&old, log_kv()).await, &["^2", "1.4.0 is active"]);
        assert_eq!(
            manager.enabled_dependents(&base).await.expect("deps"),
            std::slice::from_ref(&app)
        );
        assert!(matches!(
            manager.enabled_dependents(&id("nobody")).await,
            Err(Error::NotFound(_))
        ));

        // Stopping a dependency is refused while dependents run; the error names them.
        conflict_mentions(manager.disable(&base).await, &["disable `base`", "`app`"]);
        conflict_mentions(manager.uninstall(&base).await, &["uninstall `base`", "`app`"]);

        // An upgrade that needs review is staged: base keeps running, so `app` is
        // unaffected. (An upgrade leaving `app`'s range proceeds and suspends `app`: see
        // tests/review2.rs, `deps_*`.) A compatible one goes through.
        let bump = |version: &str| {
            package(&minimal("base", version, &[]), wasm("hello"), Some(&fixture.key))
        };
        let greedy = package(
            &with_capabilities(&minimal("base", "1.9.0", &[]), &["log", "kv", "config:read"]),
            wasm("hello"),
            Some(&fixture.key),
        );
        let staged = manager.install(&greedy, &fixture.policy()).await.expect("staged");
        assert!(staged.staged);
        assert!(
            manager
                .list()
                .await
                .expect("lists")
                .iter()
                .filter(|p| p.id == base || p.id == app)
                .all(|p| p.active && p.status == PluginStatus::Enabled)
        );
        manager.reject(&base).await.expect("rejects");
        manager.install(&bump("1.5.0"), &fixture.policy()).await.expect("compatible upgrade");
        assert!(manager.list().await.expect("lists").iter().all(|p| p.id != base || p.active));
        // Rolling back within range is fine; the refused versions were never installed.
        manager.rollback(&base).await.expect("rolls back to 1.4.0");
        assert_eq!(
            versions_of(&manager.versions(&base).await.expect("v")),
            ["1.4.0", "1.5.0"]
        );

        // Missing dependencies install fine but cannot be enabled.
        install(&fixture, &manager, &minimal("lonely", "1.0.0", &[("ghost", "*")]), "hello").await;
        conflict_mentions(manager.enable(&id("lonely"), log_kv()).await, &["`ghost`", "not installed"]);

        // Cycles are refused when the package closing them is installed.
        install(&fixture, &manager, &minimal("first", "1.0.0", &[("second", "*")]), "hello").await;
        let closing = package(
            &minimal("second", "1.0.0", &[("first", "*")]),
            wasm("hello"),
            Some(&fixture.key),
        );
        conflict_mentions(manager.install(&closing, &fixture.policy()).await, &["cycle", "`first`", "`second`"]);

        // At startup, a dependent whose dependency failed to start stays stopped.
        drop(manager);
        let component = fixture.settings().dir.join("base/1.4.0/plugin.wasm");
        let mut bytes = std::fs::read(&component).expect("read");
        bytes.push(0);
        std::fs::write(&component, bytes).expect("tamper");
        fixture.restart();
        let manager = fixture.manager().await;
        let listed = manager.list().await.expect("lists");
        for plugin in listed.iter().filter(|p| p.id == base || p.id == app) {
            assert_eq!(plugin.status, PluginStatus::Enabled);
            assert!(!plugin.active, "{} started", plugin.id);
        }
        assert!(fixture.hooks.providers("page.props").is_empty());

        // Once nothing depends on it, base can go.
        manager.disable(&app).await.expect("app disables");
        manager.disable(&base).await.expect("base disables");
        manager.uninstall(&base).await.expect("base uninstalls");
        conflict_mentions(manager.enable(&app, log_kv()).await, &["`base`", "not installed"]);
    }

    async fn the_previous_interface_runs_beside_the_current_one() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let legacy = id("legacy");
        fixture
            .install_enabled(&manager, &manifest("hello"), wasm("hello"), &["log", "kv"])
            .await;
        fixture
            .install_enabled(&manager, &manifest("legacy"), wasm("legacy"), &["log", "kv"])
            .await;
        fixture
            .install_enabled(
                &manager,
                &manifest("hostile"),
                wasm("hostile"),
                &["log", "kv", "http:fetch:api.example.com"],
            )
            .await;
        let listed = manager.list().await.expect("lists");
        let entry = listed.iter().find(|p| p.id == legacy).expect("legacy listed");
        assert_eq!(entry.manifest.api_version, "0.1");
        assert!(entry.manifest.deprecations()[0].contains("deprecated"));

        // Hooks: host imports through the 0.1 world reach the same broker.
        for calls in [1, 2] {
            let echoed = manager
                .call_hook(&legacy, "legacy.echo", json!({ "n": calls }))
                .await
                .expect("legacy hook");
            assert_eq!(echoed, json!({ "legacy": true, "calls": calls, "payload": { "n": calls } }));
        }
        assert_eq!(fixture.host.kv_value("legacy", "calls").as_deref(), Some("2"));
        assert_eq!(
            manager.call_hook(&legacy, "legacy.denied", json!(null)).await.expect("reports"),
            json!("capability_denied")
        );
        let failed = manager.call_hook(&legacy, "legacy.fail", json!(null)).await;
        assert!(
            matches!(&failed, Err(Error::Plugin(m)) if m.contains("legacy failure on purpose")),
            "{failed:?}"
        );

        // Requests: the 0.1 guest gets the request without the 0.2 fields.
        let request = |method: &str, path: &str, permission: &str| PluginRequest {
            method: method.into(),
            path: path.into(),
            principal: viewer(permission),
            ..PluginRequest::default()
        };
        let response = manager
            .handle_request(&legacy, request("GET", "items/42", "plugin.legacy.view"))
            .await
            .expect("legacy route");
        assert_eq!(response.body, b"legacy GET items/42");
        let invalid = manager
            .handle_request(&legacy, request("POST", "fail", "plugin.legacy.view"))
            .await;
        assert!(matches!(invalid, Err(Error::Validation(_))), "{invalid:?}");

        // A current guest sees the matched route and its parameters.
        let echoed = manager
            .handle_request(&id("hostile"), request("GET", "echo/widget/42", "plugin.hostile.view"))
            .await
            .expect("hostile echo");
        let body: serde_json::Value = serde_json::from_slice(&echoed.body).expect("json");
        assert_eq!(
            body,
            json!({
                "route": "echo/{kind}/{id}",
                "params": [["kind", "widget"], ["id", "42"]],
                "kind": "widget",
            })
        );

        // A 0.2 guest runs beside both: its hooks, its imports, and the route and
        // parameters 0.2 added to the request.
        let previous = id("previous");
        fixture
            .install_enabled(&manager, &manifest("previous"), wasm("previous"), &["log", "kv"])
            .await;
        assert_eq!(
            manager.call_hook(&previous, "previous.echo", json!({ "n": 1 })).await.expect("0.2 hook"),
            json!({ "previous": true, "payload": { "n": 1 } })
        );
        assert_eq!(
            manager.call_hook(&previous, "previous.denied", json!(null)).await.expect("reports"),
            json!("capability_denied")
        );
        let failed = manager.call_hook(&previous, "previous.fail", json!(null)).await;
        assert!(
            matches!(&failed, Err(Error::Plugin(m)) if m.contains("previous failure on purpose")),
            "{failed:?}"
        );
        let answer = manager
            .handle_request(
                &previous,
                PluginRequest {
                    method: "GET".into(),
                    path: "items/7".into(),
                    principal: PluginPrincipal {
                        user_id: Some("1".into()),
                        permissions: ["plugin.previous.view".to_owned()].into(),
                    },
                    ..PluginRequest::default()
                },
            )
            .await
            .expect("0.2 route");
        assert_eq!(answer.body, b"items/{id} id=7");

        // And the current guests are unaffected.
        let props = fixture.hooks.filter("page.props", json!({})).await;
        assert_eq!(props["hello"], "Hello, world!");
    }

    async fn api_version_must_match_the_component() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let cases = [
            (manifest("hello").replace("api_version = \"0.3\"", "api_version = \"0.1\""), "hello", "built against corlith:plugin@0.3.0"),
            (manifest("legacy").replace("api_version = \"0.1\"", "api_version = \"0.2\""), "legacy", "built against corlith:plugin@0.1.0"),
            (manifest("previous").replace("api_version = \"0.2\"", "api_version = \"0.3\""), "previous", "built against corlith:plugin@0.2.0"),
        ];
        for (manifest, guest, needle) in cases {
            let bytes = package(&manifest, wasm(guest), Some(&fixture.key));
            let result = manager.install(&bytes, &fixture.policy()).await;
            match result {
                Err(Error::Validation(errors)) => {
                    let text = errors.to_string();
                    assert!(text.contains(needle) && text.contains("api_version"), "{text}");
                }
                other => panic!("{guest}: expected a validation error, got {other:?}"),
            }
        }
        // Versions this host does not run are refused when the manifest is read.
        for (version, needle) in [("0.4", "newer than this host"), ("0.0", "no longer supported")] {
            let manifest = manifest("hello").replace("api_version = \"0.3\"", &format!("api_version = \"{version}\""));
            let package = corlith_plugin::Package::new(manifest.into_bytes(), wasm("hello"));
            let error = package.expect_err(version).to_string();
            assert!(error.contains(needle), "{error}");
        }
        assert!(manager.list().await.expect("lists").is_empty());
        assert!(!fixture.settings().dir.join("hello").exists());
    }

    async fn compile_cache_anchors_live_in_the_state_store() {
        let mut fixture = Fixture::new();
        let cache = fixture.root.path().join("cache");
        let runtime = || Arc::new(Runtime::with_compile_cache(&cache).expect("runtime"));
        let first = runtime();
        let manager = fixture.manager_on(first.clone(), test_limits()).await;
        fixture
            .install_enabled(&manager, &manifest("hello"), wasm("hello"), &["log", "kv"])
            .await;
        let state = std::fs::read_to_string(fixture.root.path().join("plugins.json")).expect("state");
        assert!(state.contains("\"artifact\"") && state.contains("component_sha256"), "{state}");
        assert_eq!(first.compile_cache_stats().map(|s| s.compiled), Some(1));
        drop(manager);
        drop(first);

        // A restart loads the vouched-for entry instead of compiling.
        fixture.restart();
        let second = runtime();
        let manager = fixture.manager_on(second.clone(), test_limits()).await;
        let stats = second.compile_cache_stats().expect("stats");
        assert_eq!((stats.hits, stats.compiled, stats.rejected), (1, 0, 0));
        let props = fixture.hooks.filter("page.props", json!({})).await;
        assert_eq!(props["hello"], "Hello, world!");
        drop(manager);
        drop(second);

        // A tampered entry is refused and recompiled; the plugin still starts.
        let store = cache.join("artifacts");
        let entries: Vec<std::path::PathBuf> = std::fs::read_dir(&store)
            .expect("store")
            .flat_map(|dir| std::fs::read_dir(dir.expect("dir").path()).expect("component dir"))
            .map(|entry| entry.expect("entry").path())
            .collect();
        assert_eq!(entries.len(), 1, "{entries:?}");
        let mut bytes = std::fs::read(&entries[0]).expect("read");
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        std::fs::write(&entries[0], bytes).expect("tamper");
        fixture.restart();
        let third = runtime();
        let manager = fixture.manager_on(third.clone(), test_limits()).await;
        let stats = third.compile_cache_stats().expect("stats");
        assert_eq!((stats.hits, stats.compiled, stats.rejected), (0, 1, 1));
        let props = fixture.hooks.filter("page.props", json!({})).await;
        assert_eq!(props["hello"], "Hello, world!");

        // Uninstalling forgets the entry.
        manager.uninstall(&id("hello")).await.expect("uninstalls");
        assert_eq!(std::fs::read_dir(&store).expect("store").count(), 0);
    }
}

/// A state store that can be told to fail its next saves.
struct FlakyStore {
    inner: corlith_plugin::JsonFileStateStore,
    fail: std::sync::atomic::AtomicBool,
}

#[async_trait::async_trait]
impl corlith_plugin::PluginStateStore for FlakyStore {
    async fn load(&self) -> corlith_core::Result<corlith_plugin::PluginState> {
        self.inner.load().await
    }

    async fn save(&self, state: &corlith_plugin::PluginState) -> corlith_core::Result<()> {
        if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(Error::storage("disk full"));
        }
        self.inner.save(state).await
    }

    async fn peek(&self) -> corlith_core::Result<corlith_plugin::PluginState> {
        self.inner.peek().await
    }
}

/// When the state cannot be saved, every lifecycle change is undone: the version that ran
/// before keeps running and no new files stay behind.
#[tokio::test]
async fn failed_saves_leave_the_running_version_in_place() {
    let fixture = Fixture::new();
    let store = Arc::new(FlakyStore {
        inner: corlith_plugin::JsonFileStateStore::new(fixture.root.path().join("plugins.json")),
        fail: std::sync::atomic::AtomicBool::new(false),
    });
    let services = corlith_plugin::PluginServices {
        runtime: Runtime::shared().expect("runtime"),
        host: fixture.host.clone(),
        hooks: fixture.hooks.clone(),
        permissions: fixture.permissions.clone(),
        state: store.clone(),
    };
    let manager = PluginManager::open_with_limits(&fixture.settings(), test_limits(), services)
        .await
        .expect("opens");
    let hello = id("hello");
    let base = manifest("hello");
    fixture
        .install_enabled(&manager, &base, wasm("hello"), &["log", "kv"])
        .await;
    install(&fixture, &manager, &with_version(&base, "0.2.0"), "hello").await;
    let failing = |on: bool| store.fail.store(on, std::sync::atomic::Ordering::SeqCst);
    let running = |version: &str| {
        let manager = &manager;
        let version = semver::Version::parse(version).expect("version");
        async move {
            let listed = manager.list().await.expect("lists");
            assert_eq!(listed[0].version, version);
            assert!(listed[0].active);
        }
    };

    failing(true);
    let upgrade = package(
        &with_version(&base, "0.3.0"),
        wasm("hello"),
        Some(&fixture.key),
    );
    assert!(matches!(
        manager.install(&upgrade, &fixture.policy()).await,
        Err(Error::Storage(_))
    ));
    assert!(!fixture.settings().dir.join("hello/0.3.0").exists());
    running("0.2.0").await;
    assert!(matches!(
        manager.rollback(&hello).await,
        Err(Error::Storage(_))
    ));
    running("0.2.0").await;
    assert!(matches!(
        manager.enable(&hello, caps(&["log", "kv"])).await,
        Err(Error::Storage(_))
    ));
    assert!(matches!(
        manager.disable(&hello).await,
        Err(Error::Storage(_))
    ));
    running("0.2.0").await;
    assert!(matches!(
        manager.uninstall(&hello).await,
        Err(Error::Storage(_))
    ));
    running("0.2.0").await;
    assert!(fixture.settings().dir.join("hello/0.2.0").exists());

    failing(false);
    manager
        .rollback(&hello)
        .await
        .expect("rolls back once saving works");
    running("0.1.0").await;
}
