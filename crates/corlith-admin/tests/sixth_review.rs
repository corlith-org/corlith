//! Sixth review, admin side: exploit tests written before the fixes (each names the finding
//! it proves).
//!
//! * **W1** — a limited plugin administrator cannot remove restrictions by approving or
//!   enabling a version that drops them.
//! * **W7** — a subtype rename is refused while a plugin has a type-level restriction hook for
//!   the entity type; the config-import dry run reports the same conflict.

mod common;

use std::collections::BTreeSet;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_http::testing::TestClient;
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::plugins::RemovalConfirmation;
use corlith_kernel::{App, AppContext};
use corlith_plugin::testing::example_guest;
use corlith_plugin::{Capability, Package, generate_keypair};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};

const ACCESS: &str = "entity.content.access";
const OTHER: &str = "entity.content.saved";

/// The `hostile` guest packaged as `guard` at `version`, subscribed to `hooks`.
fn guard_package(key: &SigningKey, version: &str, hooks: &[&str]) -> Vec<u8> {
    let hooks: String = hooks
        .iter()
        .map(|hook| format!("\n[[hooks]]\nname = \"{hook}\"\n"))
        .collect();
    let manifest = format!(
        "id = \"guard\"\nname = \"Guard\"\nversion = \"{version}\"\napi_version = \"0.2\"\n\
         capabilities = [\"kv\", \"entity:read:content\", \"entity:write:content\"]\n{hooks}"
    );
    let component = example_guest("hostile").unwrap_or_else(|error| panic!("{error}"));
    let mut package = Package::new(manifest.into_bytes(), component).expect("package");
    package.sign(key);
    package.to_archive().expect("archive")
}

fn kv() -> BTreeSet<Capability> {
    ["kv", "entity:read:content", "entity:write:content"]
        .iter()
        .map(|c| c.parse().expect("capability"))
        .collect()
}

async fn install(ctx: &AppContext, key: &SigningKey, version: &str, hooks: &[&str]) {
    governance::plugins::install(
        ctx,
        &Actor::testing_operator(),
        &guard_package(key, version, hooks),
    )
    .await
    .expect("installed");
}

async fn site(db: Db) -> (App, SigningKey) {
    let (key, public) = generate_keypair();
    let app = app_with(db, move |builder| {
        builder.settings(|s| {
            s.plugins.trusted_keys = vec![public];
            s.plugins.install_gate = corlith_core::settings::InstallGateSetting::Auto;
        })
    })
    .await;
    (app, key)
}

async fn enable_as_operator(ctx: &AppContext, acknowledged: &[String]) {
    let review = ctx.plugins.review(&name("guard")).await.expect("review");
    governance::plugins::enable(
        ctx,
        &Actor::testing_operator(),
        None,
        &name("guard"),
        kv(),
        &review.consent_sha256,
        acknowledged,
    )
    .await
    .expect("enabled");
}

async fn post(client: &mut TestClient, path: &str, body: Value) -> StatusCode {
    send(client, Method::POST, path, body, "/admin/plugins")
        .await
        .status
}

// ---------------------------------------------------------------------------------------
// W1

#[corlith_db::test]
async fn w1_a_limited_actor_cannot_approve_or_enable_a_version_that_removes_restrictions(db: Db) {
    let (app, key) = site(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut permissions = vec![
        "admin.access".to_owned(),
        "plugin.administer".to_owned(),
        "content.view_published".to_owned(),
        "content.view_unpublished".to_owned(),
    ];
    for subtype in ctx.subtypes.list(&name("content")).await.expect("subtypes") {
        for action in ["create", "edit_any", "delete_any"] {
            permissions.push(format!("content.{}.{action}", subtype.name));
        }
    }
    let permissions: Vec<&str> = permissions.iter().map(String::as_str).collect();
    role(ctx, "plugins", &permissions).await;
    user(ctx, "pat", &["plugins"]).await;
    let mut pat = login(&app, "pat").await;
    let mut root = login(&app, "root").await;

    // (a) Enabled with a restriction; an upgrade that drops it is staged for approval.
    install(ctx, &key, "1.0.0", &[ACCESS]).await;
    enable_as_operator(ctx, &[]).await;
    install(ctx, &key, "1.1.0", &[OTHER]).await;
    let candidate = ctx
        .plugins
        .review_candidate(&name("guard"))
        .await
        .expect("a staged candidate");
    assert_eq!(candidate.removed_restrictions, [ACCESS], "{candidate:?}");
    let approve = json!({
        "version": "1.1.0",
        "password": PASSWORD,
        "capabilities": ["kv", "entity:read:content", "entity:write:content"],
        "consent_sha256": candidate.consent_sha256,
        "acknowledge_removed": [ACCESS],
    });
    let limited = post(&mut pat, "/admin/plugins/guard/approve", approve.clone()).await;
    assert_eq!(
        limited,
        StatusCode::FORBIDDEN,
        "W1: a limited actor approved a candidate that drops a restriction hook"
    );
    assert!(
        ctx.plugins.review_candidate(&name("guard")).await.is_ok(),
        "the candidate is still staged"
    );
    let full = post(&mut root, "/admin/plugins/guard/approve", approve).await;
    assert_eq!(full, StatusCode::FOUND, "an administrator approves");

    // (b) Disabled; an upgrade that drops the hook installs without staging; enabling it
    // lifts the restriction.
    install(ctx, &key, "1.2.0", &[ACCESS, OTHER]).await;
    let staged = ctx
        .plugins
        .review_candidate(&name("guard"))
        .await
        .expect("1.2.0 stages (it widens the hooks)");
    governance::plugins::approve(
        ctx,
        &Actor::testing_operator(),
        None,
        &name("guard"),
        &"1.2.0".parse().expect("version"),
        kv(),
        &staged.consent_sha256,
        &staged.removed_restrictions,
    )
    .await
    .expect("approved");
    let removal = ctx.plugins.removal(&name("guard")).await.expect("removal");
    governance::plugins::disable(
        ctx,
        &Actor::testing_operator(),
        None,
        &name("guard"),
        Some(&RemovalConfirmation::from(&removal)),
    )
    .await
    .expect("disabled");
    install(ctx, &key, "1.3.0", &[OTHER]).await;
    let review = ctx.plugins.review(&name("guard")).await.expect("review");
    assert_eq!(review.removed_restrictions, [ACCESS], "{review:?}");
    let enable = json!({
        "password": PASSWORD,
        "capabilities": ["kv", "entity:read:content", "entity:write:content"],
        "consent_sha256": review.consent_sha256,
        "acknowledge_removed": [ACCESS],
    });
    let limited = post(&mut pat, "/admin/plugins/guard/enable", enable.clone()).await;
    assert_eq!(
        limited,
        StatusCode::FORBIDDEN,
        "W1: a limited actor enabled a version that drops a restriction hook"
    );
    let full = post(&mut root, "/admin/plugins/guard/enable", enable).await;
    assert_eq!(full, StatusCode::FOUND, "an administrator enables");
}

// ---------------------------------------------------------------------------------------
// W6 (proxy detection on the dashboard)

#[corlith_db::test]
async fn w6_the_dashboard_shows_the_unconfigured_proxy_warning(db: Db) {
    let app = app_with(db, |builder| builder).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;
    let before = page(&mut client, "/admin", "Admin/Dashboard").await;
    assert_eq!(before.props["warnings"], json!([]));

    // A request through a proxy nobody configured: a private peer carrying the header.
    let mut request = corlith_http::testing::get("/")
        .header("x-forwarded-for", "198.51.100.9")
        .body(axum::body::Body::empty())
        .expect("request");
    request
        .extensions_mut()
        .insert(axum::extract::ConnectInfo::<std::net::SocketAddr>(
            "10.0.0.2:4000".parse().expect("peer"),
        ));
    client.send(request).await;

    let after = page(&mut client, "/admin", "Admin/Dashboard").await;
    let warnings = after.props["warnings"].as_array().expect("warnings");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0]
            .as_str()
            .is_some_and(|text| text.contains("http.trusted_proxies")),
        "{warnings:?}"
    );
}

// ---------------------------------------------------------------------------------------
// W7

/// Import the current configuration minus the document `drop` (so it would be deleted).
async fn import_without(
    ctx: &AppContext,
    drop: &str,
    dry_run: bool,
) -> corlith_core::Result<corlith_entity::ImportSummary> {
    let dir = tempfile::tempdir().expect("dir");
    corlith_kernel::config_transfer::export_to_dir(ctx, &Actor::testing_operator(), dir.path())
        .await
        .expect("exports");
    std::fs::remove_file(dir.path().join(format!("{drop}.yml"))).expect("the document exists");
    let documents =
        corlith_kernel::config_transfer::Documents::from_dir(dir.path()).expect("documents");
    governance::import_config(ctx, &Actor::testing_operator(), documents, dry_run).await
}

#[corlith_db::test]
async fn w7_a_type_level_restriction_hook_blocks_subtype_changes(db: Db) {
    let (app, key) = site(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "structure", &["admin.access", "structure.administer"]).await;
    let sam = user(ctx, "sam", &["structure"]).await;
    install(ctx, &key, "1.0.0", &[ACCESS]).await;
    enable_as_operator(ctx, &[]).await;

    // Rename: the plugin's type-level hook receives every subtype and can branch on its name.
    let renamed = corlith_kernel::subtype_rename::rename_subtype(
        ctx,
        &Actor::unattended(sam.id),
        &name("content"),
        &name("page"),
        name("sheet"),
    )
    .await;
    match &renamed {
        Err(corlith_core::Error::Conflict(message)) => {
            assert!(
                message.contains("guard") && message.contains("type-level"),
                "names the plugin and the kind: {message}"
            );
        }
        other => panic!(
            "W7: renaming a subtype of a type a plugin restricts at type level was not refused: {other:?}"
        ),
    }
    let deleted = ctx
        .entity_access
        .delete_subtype(&Actor::unattended(sam.id), &name("content"), &name("page"))
        .await;
    assert!(
        matches!(&deleted, Err(corlith_core::Error::Conflict(message)) if message.contains("guard")),
        "W7: deleting was not refused: {deleted:?}"
    );
    // The configuration import's dry run reports the same conflict.
    let dry = import_without(ctx, "subtype.content.page", true).await;
    assert!(
        matches!(&dry, Err(corlith_core::Error::Conflict(message)) if message.contains("guard")),
        "W7: the import dry run does not report the conflict: {dry:?}"
    );
}

#[corlith_db::test]
async fn w7_disabled_plugins_bound_to_a_subtype_are_a_warning(db: Db) {
    let (app, key) = site(db).await;
    let ctx = app.context();
    install(ctx, &key, "1.0.0", &["entity.content.page.access"]).await;
    // Installed, never enabled: the change goes ahead, with a warning in the dry run.
    let dry = import_without(ctx, "subtype.content.page", true)
        .await
        .expect("a disabled plugin does not block");
    assert!(
        dry.warnings.iter().any(|warning| warning.contains("guard")),
        "W7: no warning about the disabled plugin: {dry:?}"
    );
    let renamed = corlith_kernel::subtype_rename::rename_subtype(
        ctx,
        &Actor::testing_operator(),
        &name("content"),
        &name("page"),
        name("sheet"),
    )
    .await;
    assert!(renamed.is_ok(), "{renamed:?}");
}
