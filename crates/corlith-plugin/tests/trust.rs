//! Publisher pinning and key rotation, consent binding, package assets, the manifest's
//! configuration schema, shared-directory safety, and the call guards (concurrency limits
//! and the circuit breaker).

mod common;

use std::time::{Duration, Instant};

use common::{Fixture, caps, id, manifest, package, test_limits, wasm, with_version};
use corlith_core::Error;
use corlith_plugin::{
    InstallPolicy, Limits, Package, PluginStatus, RotationStatement, generate_keypair,
};
use ed25519_dalek::SigningKey;
use serde_json::json;

fn hello(version: &str) -> String {
    with_version(&manifest("hello"), version)
}

fn signed(manifest: &str, key: &SigningKey, rotation: Option<RotationStatement>) -> Vec<u8> {
    let mut package = Package::new(manifest.as_bytes().to_vec(), wasm("hello")).expect("valid");
    package.set_rotation(rotation);
    package.sign(key);
    package.to_archive().expect("packs")
}

#[tokio::test]
async fn a_different_publisher_key_inherits_nothing() {
    let fixture = Fixture::new();
    let manager = fixture.manager().await;
    // A second publisher the site trusts (its settings list both keys).
    let (other, other_public) = (fixture.other.clone(), fixture.other_public.clone());
    let policy = fixture.policy();
    fixture
        .install_enabled(&manager, &hello("0.1.0"), wasm("hello"), &["log", "kv"])
        .await;
    assert_eq!(fixture.hooks.providers("page.props"), ["plugin:hello"]);

    // Another trusted publisher ships the next version of someone else's plugin: it is
    // staged for review beside the running version, which keeps running.
    let hijack = manager
        .install(&signed(&hello("0.2.0"), &other, None), &policy)
        .await
        .expect("installs, for review");
    assert_eq!(hijack.status, PluginStatus::NeedsReview);
    assert!(hijack.granted.is_empty(), "{:?}", hijack.granted);
    assert!(!hijack.active && hijack.staged);
    let change = hijack.publisher_change.expect("reported");
    assert_eq!(
        change.previous.as_deref(),
        Some(fixture.public_key.as_str())
    );
    assert_eq!(change.current.as_deref(), Some(other_public.as_str()));
    assert_eq!(fixture.hooks.providers("page.props"), ["plugin:hello"]);
    let running = manager.review(&id("hello")).await.expect("review");
    assert!(running.publisher_change.is_none());
    let review = manager
        .review_candidate(&id("hello"))
        .await
        .expect("review");
    assert!(review.publisher_change.is_some() && review.staged);
    assert_eq!(review.version, semver::Version::new(0, 2, 0));

    // An administrator who reviewed it can approve it; it gets only what is granted now,
    // and its key becomes the pinned one.
    manager
        .approve(
            &id("hello"),
            &review.version,
            caps(&["log", "kv"]),
            &review.consent_sha256,
        )
        .await
        .expect("approves");
    let listed = manager.list().await.expect("lists");
    assert_eq!(listed[0].version, semver::Version::new(0, 2, 0));
    assert!(listed[0].publisher_change.is_none() && listed[0].active);

    // Rolling back to the original publisher's version is a change of publisher too.
    let back = manager.rollback(&id("hello")).await.expect("rolls back");
    assert_eq!(back.status, PluginStatus::NeedsReview);
    assert!(back.granted.is_empty() && back.staged);
    assert!(back.publisher_change.is_some());
    assert_eq!(fixture.hooks.providers("page.props"), ["plugin:hello"]);
    manager
        .approve(
            &id("hello"),
            &back.version,
            caps(&["log", "kv"]),
            &back.consent_sha256,
        )
        .await
        .expect("approves");
    let listed = manager.list().await.expect("lists");
    assert_eq!(listed[0].version, semver::Version::new(0, 1, 0));
    assert!(listed[0].publisher_change.is_none() && listed[0].active);
}

#[tokio::test]
async fn a_rotation_statement_from_the_pinned_key_hands_the_plugin_over() {
    let fixture = Fixture::new();
    let manager = fixture.manager().await;
    let (next, next_public) = generate_keypair();
    let (stranger, _) = generate_keypair();
    let policy = InstallPolicy {
        allow_unsigned: false,
        trusted_keys: vec![fixture.public_key.clone(), next_public.clone()],
        ..InstallPolicy::default()
    };
    fixture
        .install_enabled(&manager, &hello("0.1.0"), wasm("hello"), &["log", "kv"])
        .await;
    let hello_id = id("hello");

    // A statement not made by the pinned key does not count.
    let forged = RotationStatement::sign(&stranger, &hello_id, &next_public);
    let forged_install = manager
        .install(&signed(&hello("0.2.0"), &next, Some(forged)), &policy)
        .await
        .expect("installs, for review");
    assert_eq!(forged_install.status, PluginStatus::NeedsReview);
    assert!(forged_install.granted.is_empty());

    // A statement for another plugin id does not count either.
    let fresh = Fixture::new();
    let manager = fresh.manager().await;
    let policy = InstallPolicy {
        allow_unsigned: false,
        trusted_keys: vec![fresh.public_key.clone(), next_public.clone()],
        ..InstallPolicy::default()
    };
    fresh
        .install_enabled(&manager, &hello("0.1.0"), wasm("hello"), &["log", "kv"])
        .await;
    let elsewhere = RotationStatement::sign(&fresh.key, &id("other"), &next_public);
    let wrong_id = manager
        .install(&signed(&hello("0.2.0"), &next, Some(elsewhere)), &policy)
        .await
        .expect("installs, for review");
    assert_eq!(wrong_id.status, PluginStatus::NeedsReview);

    // The genuine statement keeps the plugin running under its new key.
    let genuine = RotationStatement::sign(&fresh.key, &hello_id, &next_public);
    manager
        .enable(&hello_id, caps(&["log", "kv"]))
        .await
        .expect("re-enabled after review");
    let rotated = manager
        .install(&signed(&hello("0.3.0"), &next, Some(genuine)), &policy)
        .await
        .expect("installs");
    assert_eq!(rotated.status, PluginStatus::Enabled);
    assert!(rotated.publisher_change.is_none());
    assert!(rotated.active);
}

#[tokio::test]
async fn assets_are_served_only_safely() {
    let fixture = Fixture::new();
    let manager = fixture.manager().await;
    let mut package =
        Package::new(hello("0.1.0").into_bytes(), wasm("hello")).expect("valid package");
    for (path, data) in [
        ("img/logo.png", &b"\x89PNG"[..]),
        ("page.html", b"<script>alert(1)</script>"),
        ("icon.svg", b"<svg onload=alert(1)/>"),
        ("app.js", b"alert(1)"),
        ("notes.txt", b"hi"),
    ] {
        package.insert_asset(path, data.to_vec()).expect("asset");
    }
    package.sign(&fixture.key);
    let installed = manager
        .install(&package.to_archive().expect("packs"), &fixture.policy())
        .await
        .expect("installs");
    let hello_id = id("hello");
    let version = installed.version.clone();
    // Not served while the plugin is not running.
    assert!(matches!(
        manager.asset(&hello_id, &version, "img/logo.png").await,
        Err(Error::NotFound(_))
    ));
    manager
        .enable(&hello_id, caps(&["log", "kv"]))
        .await
        .expect("enables");
    let logo = manager
        .asset(&hello_id, &version, "img/logo.png")
        .await
        .expect("served");
    assert_eq!(logo.body, b"\x89PNG");
    assert_eq!(logo.content_type, "image/png");
    let header = |name: &str| {
        logo.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    assert!(header("cache-control").contains("immutable"));
    assert!(header("etag").contains("0.1.0"));
    assert_eq!(header("x-content-type-options"), "nosniff");
    assert!(header("content-security-policy").contains("sandbox"));
    assert!(
        manager
            .asset(&hello_id, &version, "notes.txt")
            .await
            .is_ok()
    );
    for hostile in [
        "page.html",
        "icon.svg",
        "app.js",
        "../plugin.toml",
        "img/../../plugin.toml",
        "/img/logo.png",
        "IMG/logo.png",
        "img\\logo.png",
        "img/logo.png/",
        "",
        "plugin.wasm",
        "missing.png",
    ] {
        let result = manager.asset(&hello_id, &version, hostile).await;
        assert!(
            matches!(result, Err(Error::NotFound(_))),
            "{hostile:?}: {result:?}"
        );
    }
    // Only the active version, never another one.
    let other = semver::Version::new(0, 0, 9);
    assert!(
        manager
            .asset(&hello_id, &other, "img/logo.png")
            .await
            .is_err()
    );

    // A file changed on disk is never served, and the plugin does not start again.
    let file = fixture
        .settings()
        .dir
        .join("hello/0.1.0/assets/img/logo.png");
    std::fs::write(&file, b"<html>evil</html>").expect("tamper");
    let tampered = manager.asset(&hello_id, &version, "img/logo.png").await;
    assert!(matches!(tampered, Err(Error::Plugin(_))), "{tampered:?}");
    let restart = manager.enable(&hello_id, caps(&["log", "kv"])).await;
    assert!(matches!(restart, Err(Error::Plugin(_))), "{restart:?}");
}

#[tokio::test]
async fn configuration_defaults_and_required_settings_apply() {
    let fixture = Fixture::new();
    let manager = fixture.manager().await;
    let manifest = format!(
        "{}\n[config.limit]\ntype = \"integer\"\ntitle = \"Limit\"\nrequired = true\n",
        hello("0.1.0")
    );
    let bytes = package(&manifest, wasm("hello"), Some(&fixture.key));
    manager
        .install(&bytes, &fixture.policy())
        .await
        .expect("installs");
    let hello_id = id("hello");
    let missing = manager.enable(&hello_id, caps(&["log", "kv"])).await;
    assert!(
        matches!(&missing, Err(Error::Validation(e)) if e.to_string().contains("limit")),
        "{missing:?}"
    );
    fixture.host.set_config("hello", "limit", json!("ten"));
    assert!(
        manager
            .enable(&hello_id, caps(&["log", "kv"]))
            .await
            .is_err()
    );
    fixture.host.set_config("hello", "limit", json!(10));
    manager
        .enable(&hello_id, caps(&["log", "kv"]))
        .await
        .expect("enables once the required setting is valid");
    let effective = manager.config(&hello_id).await.expect("config");
    assert_eq!(effective[&id("greeting")], Some(json!("Hello")));
    assert_eq!(effective[&id("limit")], Some(json!(10)));
    // A new required setting in an upgrade is a widening: it needs review.
    let upgrade = format!(
        "{manifest}\n[config.token]\ntype = \"string\"\ntitle = \"Token\"\nrequired = true\n"
    )
    .replace("version = \"0.1.0\"", "version = \"0.2.0\"");
    let upgraded = manager
        .install(
            &package(&upgrade, wasm("hello"), Some(&fixture.key)),
            &fixture.policy(),
        )
        .await
        .expect("installs");
    assert_eq!(upgraded.status, PluginStatus::NeedsReview);
}

#[tokio::test]
async fn a_stale_instance_never_deletes_another_instances_files() {
    let fixture = Fixture::new();
    let stale = fixture.manager().await;
    let current = fixture.manager().await;
    fixture
        .install_enabled(&current, &hello("0.1.0"), wasm("hello"), &["log", "kv"])
        .await;
    // `stale` does not know about the install and installs the same version.
    let bytes = package(&hello("0.1.0"), wasm("hello"), Some(&fixture.key));
    let result = stale.install(&bytes, &fixture.policy()).await;
    assert!(matches!(result, Err(Error::Conflict(_))), "{result:?}");
    let dir = fixture.settings().dir.join("hello/0.1.0");
    assert!(
        dir.join("plugin.wasm").is_file(),
        "the installed version survived"
    );
    // And the running instance still serves it.
    let props = fixture.hooks.filter("page.props", json!({})).await;
    assert_eq!(props["hello"], "Hello, world!");
}

#[tokio::test]
async fn repeated_faults_suspend_a_plugin_and_saturation_fails_fast() {
    let fixture = Fixture::new();
    let limits = Limits {
        fuel: 50_000_000,
        breaker_threshold: 2,
        breaker_cooldown: Duration::from_secs(60),
        max_concurrent_calls_per_plugin: 1,
        max_queued_calls_per_plugin: 0,
        ..test_limits()
    };
    let manager = fixture.manager_with(limits).await;
    fixture
        .install_enabled(&manager, &manifest("hello"), wasm("hello"), &["log", "kv"])
        .await;
    let hostile_caps = ["log", "kv", "http:fetch:api.example.com"];
    fixture
        .install_enabled(
            &manager,
            &manifest("hostile"),
            wasm("hostile"),
            &hostile_caps,
        )
        .await;
    let hostile = id("hostile");

    // While one call runs, a second one for the same plugin is refused at once.
    let sleeper = {
        let manager = std::sync::Arc::new(manager);
        let running = manager.clone();
        let handle = tokio::spawn(async move {
            running
                .call_hook(&id("hostile"), "hostile.sleep", json!(null))
                .await
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        let started = Instant::now();
        let busy = manager
            .call_hook(&hostile, "hostile.static", json!(null))
            .await;
        assert!(
            matches!(&busy, Err(Error::Plugin(m)) if m.starts_with("busy")),
            "{busy:?}"
        );
        assert!(started.elapsed() < Duration::from_millis(500));
        let slept = handle.await.expect("joined");
        assert!(slept.is_err(), "the sleeper hit its deadline");
        manager
    };
    let manager = sleeper;

    // The sleeper's timeout was the first fault; one more trips the breaker.
    let fault = manager
        .call_hook(&hostile, "hostile.loop", json!(null))
        .await;
    assert!(
        matches!(&fault, Err(Error::Plugin(m)) if m.contains("out of fuel")),
        "{fault:?}"
    );
    let started = Instant::now();
    let suspended = manager
        .call_hook(&hostile, "hostile.static", json!(null))
        .await;
    assert!(
        matches!(&suspended, Err(Error::Plugin(m)) if m.starts_with("suspended")),
        "{suspended:?}"
    );
    assert!(started.elapsed() < Duration::from_millis(100));
    let listed = manager.list().await.expect("lists");
    let hostile_entry = listed.iter().find(|p| p.id == hostile).expect("listed");
    assert!(hostile_entry.suspended);
    // Other plugins are unaffected.
    let props = fixture.hooks.filter("page.props", json!({})).await;
    assert_eq!(props["hello"], "Hello, world!");
}
