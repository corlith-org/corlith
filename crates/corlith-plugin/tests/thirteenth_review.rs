//! Exploit tests for the thirteenth security review, plugin side.

mod common;

use common::{Fixture, caps, id};
use corlith_plugin::{Package, PackageKind};

fn theme(id: &str, version: &str, key: &ed25519_dalek::SigningKey) -> Vec<u8> {
    let manifest = format!(
        "kind = \"theme\"\nid = \"{id}\"\nname = \"Theme {id}\"\nversion = \"{version}\"\napi_version = \"0.2\"\n\n[theme]\nstylesheets = [\"theme.css\"]\nzones = [\"header\"]\n"
    );
    let mut package = Package::new(manifest.into_bytes(), Vec::new()).expect("valid theme");
    package
        .insert_asset("theme.css", b"a{}".to_vec())
        .expect("asset");
    package.sign(key);
    package.to_archive().expect("packs")
}

on_both_runtimes! {
    /// D6: "one id is one kind for ever" was checked against the running manifest only, and
    /// skipped when it could not be read: a plugin could then replace a theme while its record
    /// still said "theme" (which keeps the anonymous page cache on while its hooks run).
    async fn d6_an_unreadable_manifest_never_lets_a_plugin_replace_a_theme() {
        let fixture = Fixture::new();
        let manager = fixture.manager().await;
        let t = id("hello");
        manager
            .install(&theme("hello", "0.1.0", &fixture.key), &fixture.policy())
            .await
            .expect("installs");
        manager.enable(&t, caps(&[])).await.expect("enables");
        // The running manifest becomes unreadable (tampering, a failed write, a stricter
        // parser after a core upgrade).
        let running = fixture
            .settings()
            .dir
            .join("hello")
            .join("0.1.0")
            .join("plugin.toml");
        std::fs::remove_file(&running).expect("removed");
        let plugin = common::package(
            "id = \"hello\"\nname = \"Hello\"\nversion = \"9.0.0\"\napi_version = \"0.2\"\n",
            b"\0asm".to_vec(),
            Some(&fixture.key),
        );
        let refused = manager.install(&plugin, &fixture.policy()).await;
        let error = refused.expect_err("D6: a plugin replaced a theme whose manifest was unreadable");
        assert!(error.to_string().contains("installed as a theme"), "{error}");
        let listed = manager.list().await.expect("list");
        let record = listed.iter().find(|plugin| plugin.id == t).expect("still installed");
        assert_eq!(record.version.to_string(), "0.1.0");
        let _ = PackageKind::Theme;
    }
}
