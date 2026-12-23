//! `plugins.install_gate` end to end, through the install path the admin upload and the
//! command line use (`Plugins::install` with the application's `install_policy`): for each
//! mode, an upgrade of an ordinary plugin and of a security-critical one. Owner decision:
//! upgrades stay automatic, except that by default (`stage_security_critical`) a
//! security-critical plugin's upgrade is staged and the running version keeps running
//! until an administrator approves it.

mod common;

use std::collections::BTreeSet;

use common::*;
use corlith_core::Identifier;
use corlith_core::settings::InstallGateSetting;
use corlith_db::Db;
use corlith_kernel::App;
use corlith_plugin::testing::{example_guest, examples_dir};
use corlith_plugin::{Capability, Package, generate_keypair};
use ed25519_dalek::SigningKey;

const GUARD_GRANT: [&str; 3] = ["kv", "entity:read:content", "entity:write:content"];

/// `hello` (decorates pages only: not security-critical) at `version`.
fn hello(version: &str, key: &SigningKey) -> Vec<u8> {
    let manifest = std::fs::read_to_string(examples_dir().join("hello/plugin.toml"))
        .expect("manifest")
        .replace("version = \"0.1.0\"", &format!("version = \"{version}\""));
    signed(manifest, "hello", key)
}

/// A restriction plugin on content access (security-critical) at `version`.
fn guard(version: &str, key: &SigningKey) -> Vec<u8> {
    let manifest = format!(
        "id = \"guard\"\nname = \"Guard\"\nversion = \"{version}\"\napi_version = \"0.3\"\n\
         capabilities = [{}]\n\n[[hooks]]\nname = \"entity.content.access\"\n",
        GUARD_GRANT.map(|c| format!("\"{c}\"")).join(", ")
    );
    signed(manifest, "hostile", key)
}

fn signed(manifest: String, guest: &str, key: &SigningKey) -> Vec<u8> {
    let component = example_guest(guest).unwrap_or_else(|error| panic!("{error}"));
    let mut package = Package::new(manifest.into_bytes(), component).expect("package");
    package.sign(key);
    package.to_archive().expect("archive")
}

fn id(name: &str) -> Identifier {
    Identifier::new(name).expect("id")
}

fn grant(list: &[&str]) -> BTreeSet<Capability> {
    list.iter()
        .map(|c| c.parse().expect("capability"))
        .collect()
}

async fn install_enabled(app: &App, package: &[u8], name: &str, granted: &[&str]) {
    let ctx = app.context();
    corlith_kernel::governance::plugins::install(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        package,
    )
    .await
    .expect("installed");
    let review = ctx.plugins.review(&id(name)).await.expect("review");
    corlith_kernel::governance::plugins::enable(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &id(name),
        grant(granted),
        &review.consent_sha256,
        &[],
    )
    .await
    .expect("enabled");
}

/// The running version of `name` and whether an update waits beside it.
async fn running(app: &App, name: &str) -> (String, bool, Option<String>) {
    let listed = app.context().plugins.list().await.expect("list");
    let plugin = listed
        .iter()
        .find(|plugin| plugin.id == id(name))
        .expect("installed");
    (
        plugin.version.to_string(),
        plugin.active,
        plugin
            .candidate
            .as_ref()
            .map(|candidate| candidate.version.to_string()),
    )
}

/// Install both plugins at 1.0.0 (enabled), then upload their 2.0.0 upgrades (same
/// publisher, nothing new requested: no review needed). Returns what each upgrade did:
/// staged or not.
async fn upgrade_both(db: Db, gate: Option<InstallGateSetting>) -> (App, bool, bool) {
    let (key, public) = generate_keypair();
    let app = app_with(db, move |builder| {
        builder.settings(move |settings| {
            settings.plugins.trusted_keys = vec![public];
            if let Some(gate) = gate {
                settings.plugins.install_gate = gate;
            }
        })
    })
    .await;
    install_enabled(&app, &hello("1.0.0", &key), "hello", &["log", "kv"]).await;
    install_enabled(&app, &guard("1.0.0", &key), "guard", &GUARD_GRANT).await;
    let ctx = app.context();
    let ordinary = corlith_kernel::governance::plugins::install(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        &hello("2.0.0", &key),
    )
    .await
    .expect("hello upgrade");
    let critical = corlith_kernel::governance::plugins::install(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        &guard("2.0.0", &key),
    )
    .await
    .expect("guard upgrade");
    (app, ordinary.staged, critical.staged)
}

#[corlith_db::test]
async fn auto_activates_every_upgrade(db: Db) {
    let (app, ordinary, critical) = upgrade_both(db, Some(InstallGateSetting::Auto)).await;
    assert!(!ordinary && !critical, "staged: {ordinary} {critical}");
    assert_eq!(running(&app, "hello").await, ("2.0.0".into(), true, None));
    assert_eq!(running(&app, "guard").await, ("2.0.0".into(), true, None));
}

/// The default: an ordinary plugin's upgrade activates; a security-critical one's is
/// staged, the old version keeps running (and restricting) until it is approved.
#[corlith_db::test]
async fn by_default_security_critical_upgrades_wait_for_approval(db: Db) {
    let (app, ordinary, critical) = upgrade_both(db, None).await;
    assert!(!ordinary, "the ordinary upgrade was staged");
    assert!(critical, "the security-critical upgrade was activated");
    assert_eq!(running(&app, "hello").await, ("2.0.0".into(), true, None));
    assert_eq!(
        running(&app, "guard").await,
        ("1.0.0".into(), true, Some("2.0.0".into())),
        "the old version keeps running beside the staged update"
    );
    let ctx = app.context();
    let candidate = ctx
        .plugins
        .list()
        .await
        .expect("list")
        .into_iter()
        .find(|plugin| plugin.id == id("guard"))
        .and_then(|plugin| plugin.candidate)
        .expect("staged");
    corlith_kernel::governance::plugins::approve(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &id("guard"),
        &candidate.version,
        grant(&GUARD_GRANT),
        &candidate.consent_sha256,
        &[],
    )
    .await
    .expect("approved");
    assert_eq!(running(&app, "guard").await, ("2.0.0".into(), true, None));
}

#[corlith_db::test]
async fn stage_security_critical_is_the_same_when_named(db: Db) {
    let (app, ordinary, critical) =
        upgrade_both(db, Some(InstallGateSetting::StageSecurityCritical)).await;
    assert!(!ordinary && critical, "staged: {ordinary} {critical}");
    assert_eq!(running(&app, "hello").await.0, "2.0.0");
    assert_eq!(running(&app, "guard").await.0, "1.0.0");
}

#[corlith_db::test]
async fn stage_all_stages_every_upgrade(db: Db) {
    let (app, ordinary, critical) = upgrade_both(db, Some(InstallGateSetting::StageAll)).await;
    assert!(ordinary && critical, "staged: {ordinary} {critical}");
    assert_eq!(
        running(&app, "hello").await,
        ("1.0.0".into(), true, Some("2.0.0".into()))
    );
    assert_eq!(
        running(&app, "guard").await,
        ("1.0.0".into(), true, Some("2.0.0".into()))
    );
}
