//! Theme packages: the same signing, publisher pins, review, staging, activation and
//! rollback as plugin packages, but no code, no capabilities and no way to reach data.

mod common;

use common::{Fixture, caps, id};
use corlith_plugin::{Package, PackageKind, PluginStatus};

fn manifest(id: &str, version: &str, theme: &str) -> String {
    format!(
        "kind = \"theme\"\nid = \"{id}\"\nname = \"Theme {id}\"\nversion = \"{version}\"\napi_version = \"0.2\"\n\n[theme]\n{theme}\n"
    )
}

fn package(
    manifest: &str,
    assets: &[(&str, &[u8])],
    key: Option<&ed25519_dalek::SigningKey>,
) -> Vec<u8> {
    let mut package = Package::new(manifest.as_bytes().to_vec(), Vec::new()).expect("valid theme");
    for (path, bytes) in assets {
        package.insert_asset(path, bytes.to_vec()).expect("asset");
    }
    if let Some(key) = key {
        package.sign(key);
    }
    package.to_archive().expect("packs")
}

const SHEETS_V1: &str = "stylesheets = [\"theme.css\"]\nzones = [\"header\", \"footer\"]";
const SHEETS_V2: &str =
    "stylesheets = [\"theme.css\", \"extra.css\"]\nzones = [\"header\", \"footer\"]";

#[test]
fn a_theme_manifest_cannot_ask_for_code_or_authority() {
    for extra in [
        "capabilities = [\"kv\"]\n",
        "security_critical = true\n",
        "[[hooks]]\nname = \"entity.content.access\"\n",
        "[[routes]]\nmethod = \"GET\"\npath = \"\"\npermission = \"content.view\"\n",
        "[[permissions]]\nid = \"plugin.t.x\"\ntitle = \"X\"\n",
        "[config.colour]\ntype = \"string\"\ntitle = \"C\"\n",
        "[dependencies]\nother = \"^1\"\n",
    ] {
        // Keys before `[theme]` stay top-level keys.
        let text = format!(
            "kind = \"theme\"\nid = \"t\"\nname = \"T\"\nversion = \"1.0.0\"\napi_version = \"0.2\"\n{extra}\n[theme]\n"
        );
        let error = Package::new(text.into_bytes(), Vec::new()).expect_err(extra);
        assert!(
            error.to_string().contains("runs no code") || error.to_string().contains("theme"),
            "{extra}: {error}"
        );
    }
    // A theme without its declaration, and a plugin with one.
    assert!(
        Package::new(
            b"kind = \"theme\"\nid = \"t\"\nname = \"T\"\nversion = \"1.0.0\"\napi_version = \"0.2\"\n".to_vec(),
            Vec::new()
        )
        .is_err()
    );
    assert!(
        Package::new(
            b"id = \"t\"\nname = \"T\"\nversion = \"1.0.0\"\napi_version = \"0.2\"\n[theme]\n"
                .to_vec(),
            b"\0asm".to_vec()
        )
        .is_err()
    );
}

#[test]
fn a_theme_package_carrying_a_component_is_refused() {
    let text = manifest("t", "1.0.0", SHEETS_V1);
    let error = Package::new(text.clone().into_bytes(), b"\0asm\x0d\0\x01\0".to_vec())
        .expect_err("refused");
    assert!(error.to_string().contains("carries no code"), "{error}");
    // The archive form: a `plugin.wasm` next to a theme manifest.
    let plugin_manifest = "id = \"t\"\nname = \"T\"\nversion = \"1.0.0\"\napi_version = \"0.2\"\n";
    let mut with_code =
        Package::new(plugin_manifest.as_bytes().to_vec(), b"\0asm".to_vec()).expect("plugin");
    with_code
        .insert_asset("theme.css", b"a{}".to_vec())
        .expect("asset");
    let archive = with_code.to_archive().expect("packs");
    // Swap the manifest inside: unpack, rewrite, repack by hand.
    let dir = tempfile::tempdir().expect("tempdir");
    corlith_plugin::unpack_to(&archive, dir.path()).expect("unpacks");
    std::fs::write(dir.path().join("plugin.toml"), text).expect("writes");
    let error = corlith_plugin::pack(dir.path()).expect_err("refused");
    assert!(error.to_string().contains("carries no code"), "{error}");
}

#[test]
fn a_theme_cannot_carry_files_outside_its_assets() {
    let mut package =
        Package::new(manifest("t", "1.0.0", SHEETS_V1).into_bytes(), Vec::new()).expect("theme");
    for bad in [
        "../evil.css",
        "/etc/passwd",
        "a/../../b.png",
        "C:\\x.png",
        ".hidden.css",
    ] {
        assert!(package.insert_asset(bad, b"x".to_vec()).is_err(), "{bad}");
    }
}

#[test]
fn a_theme_package_round_trips_without_a_component() {
    let bytes = package(
        &manifest("t", "1.0.0", SHEETS_V1),
        &[("theme.css", b"a{color:red}")],
        None,
    );
    let parsed = Package::from_archive(&bytes).expect("reads");
    assert_eq!(parsed.manifest.kind, PackageKind::Theme);
    assert!(parsed.component().is_empty());
    let dir = tempfile::tempdir().expect("tempdir");
    parsed.write_to(dir.path()).expect("writes");
    assert!(!dir.path().join("plugin.wasm").exists());
    assert_eq!(Package::from_dir(dir.path()).expect("reads back"), parsed);
}

on_both_runtimes! {
    async fn a_theme_installs_reviews_and_runs_with_nothing_to_grant() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let bytes = package(
            &manifest("harbour", "1.0.0", SHEETS_V1),
            &[("theme.css", b"a{color:red}"), ("img/bg.png", b"\x89PNG")],
            Some(&fixture.key),
        );
        let installed = manager.install(&bytes, &fixture.policy()).await.expect("installs");
        assert_eq!(installed.status, PluginStatus::Disabled);
        let review = manager.review(&id("harbour")).await.expect("review");
        assert!(review.capabilities.is_empty() && review.hooks.is_empty());
        // Not running yet: no files.
        assert!(manager.theme_files(&id("harbour")).await.is_err());
        assert!(manager.running_identity(&id("harbour")).is_none());
        manager
            .enable_reviewed(&id("harbour"), caps(&[]), &review.consent_sha256)
            .await
            .expect("enables");
        let files = manager.theme_files(&id("harbour")).await.expect("files");
        assert_eq!(files.files.len(), 2);
        assert_eq!(files.files["theme.css"], b"a{color:red}");
        assert!(files.identity.starts_with("harbour@1.0.0#"));
        assert_eq!(manager.running_identity(&id("harbour")), Some(files.identity));
        // It registered nothing and cannot be called.
        assert!(manager.call_hook(&id("harbour"), "anything", serde_json::json!({})).await.is_err());
    }

    async fn an_upgrade_that_adds_a_stylesheet_waits_for_review() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let theme = id("harbour");
        let v1 = package(&manifest("harbour", "1.0.0", SHEETS_V1), &[("theme.css", b"a{}")], Some(&fixture.key));
        manager.install(&v1, &fixture.policy()).await.expect("installs");
        manager.enable(&theme, caps(&[])).await.expect("enables");
        // Changed contents of a file it had: activates at once.
        let v11 = package(&manifest("harbour", "1.1.0", SHEETS_V1), &[("theme.css", b"a{color:blue}")], Some(&fixture.key));
        let upgraded = manager.install(&v11, &fixture.policy()).await.expect("installs");
        assert!(!upgraded.staged, "{upgraded:?}");
        assert!(manager.running_identity(&theme).expect("running").starts_with("harbour@1.1.0#"));
        // A new stylesheet: staged beside the running version, which keeps running.
        let v2 = package(
            &manifest("harbour", "2.0.0", SHEETS_V2),
            &[("theme.css", b"a{}"), ("extra.css", b"b{}")],
            Some(&fixture.key),
        );
        let staged = manager.install(&v2, &fixture.policy()).await.expect("stages");
        assert!(staged.staged, "{staged:?}");
        let candidate = manager.review_candidate(&theme).await.expect("candidate");
        assert!(
            candidate.reasons.iter().any(|reason| reason.contains("theme stylesheet `extra.css`")),
            "{:?}",
            candidate.reasons
        );
        assert!(manager.running_identity(&theme).expect("running").starts_with("harbour@1.1.0#"));
        // Approved, it runs; rolled back, the earlier version runs again.
        manager
            .approve(&theme, &"2.0.0".parse().expect("version"), caps(&[]), &candidate.consent_sha256)
            .await
            .expect("approves");
        assert!(manager.running_identity(&theme).expect("running").starts_with("harbour@2.0.0#"));
        manager.rollback(&theme).await.expect("rolls back");
        assert!(manager.running_identity(&theme).expect("running").starts_with("harbour@1.1.0#"));
    }

    async fn a_plugin_cannot_replace_a_theme_or_a_theme_a_plugin() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let v1 = package(&manifest("hello", "0.1.0", SHEETS_V1), &[("theme.css", b"a{}")], Some(&fixture.key));
        manager.install(&v1, &fixture.policy()).await.expect("installs");
        // Refused before anything is compiled, so the component's contents do not matter.
        let plugin = common::package(
            "id = \"hello\"\nname = \"Hello\"\nversion = \"9.0.0\"\napi_version = \"0.2\"\n",
            b"\0asm".to_vec(),
            Some(&fixture.key),
        );
        let error = manager.install(&plugin, &fixture.policy()).await.expect_err("refused");
        assert!(error.to_string().contains("installed as a theme"), "{error}");
    }

    async fn an_unsigned_or_untrusted_theme_is_refused_like_a_plugin() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let unsigned = package(&manifest("t", "1.0.0", SHEETS_V1), &[("theme.css", b"a{}")], None);
        assert!(manager.install(&unsigned, &fixture.policy()).await.is_err());
        let (stranger, _) = corlith_plugin::generate_keypair();
        let untrusted = package(&manifest("t", "1.0.0", SHEETS_V1), &[("theme.css", b"a{}")], Some(&stranger));
        assert!(manager.install(&untrusted, &fixture.policy()).await.is_err());
    }
}
