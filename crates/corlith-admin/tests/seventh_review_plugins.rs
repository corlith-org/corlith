//! Seventh review, admin side of the plugin findings: exploit tests written before the fixes
//! (each names the finding it proves).
//!
//! * **X15** — a limited plugin administrator cannot enable a version that lacks what the plugin
//!   last enforced once retention dropped the version that enforced it.
//! * **W7** (remainder) — a subtype renamed or a field deleted while a restricting plugin is not
//!   running must be acknowledged, with full authority, when it is enabled again; deleting a
//!   field is refused while such a plugin runs.

mod common;

use std::collections::BTreeSet;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::Error;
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
const CAPABILITIES: [&str; 3] = ["kv", "entity:read:content", "entity:write:content"];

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

fn granted() -> BTreeSet<Capability> {
    CAPABILITIES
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

async fn enable_as_operator(ctx: &AppContext, acknowledged: &[String]) -> corlith_core::Result<()> {
    let review = ctx.plugins.review(&name("guard")).await.expect("review");
    governance::plugins::enable(
        ctx,
        &Actor::testing_operator(),
        None,
        &name("guard"),
        granted(),
        &review.consent_sha256,
        acknowledged,
    )
    .await
}

async fn disable_as_operator(ctx: &AppContext) {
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
}

/// A role holding `plugin.administer` and everything the guard's capabilities need, and a
/// signed-in user `pat` with it: a limited plugin administrator.
async fn limited_administrator(app: &App) -> TestClient {
    let ctx = app.context();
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
    login(app, "pat").await
}

fn enable_body(ctx_review: &corlith_plugin::PluginReview) -> Value {
    json!({
        "password": PASSWORD,
        "capabilities": CAPABILITIES,
        "consent_sha256": ctx_review.consent_sha256,
        "acknowledge_removed": ctx_review.removed_restrictions,
    })
}

async fn post(client: &mut TestClient, path: &str, body: Value) -> StatusCode {
    send(client, Method::POST, path, body, "/admin/plugins")
        .await
        .status
}

// ---------------------------------------------------------------------------------------
// X15

#[corlith_db::test]
async fn x15_a_limited_actor_cannot_enable_once_retention_dropped_the_enforced_version(db: Db) {
    let (app, key) = site(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut pat = limited_administrator(&app).await;
    let mut root = login(&app, "root").await;
    install(ctx, &key, "1.0.0", &[ACCESS]).await;
    enable_as_operator(ctx, &[]).await.expect("enabled");
    disable_as_operator(ctx).await;
    // While it is disabled, three versions without the restriction install without staging, so
    // retention drops 1.0.0.
    for version in ["1.1.0", "1.2.0", "1.3.0"] {
        install(ctx, &key, version, &[]).await;
    }
    let review = ctx.plugins.review(&name("guard")).await.expect("review");
    assert_eq!(
        review.removed_restrictions,
        [ACCESS],
        "X15: enabling lists nothing removed once retention dropped the enforced version"
    );
    let limited = post(
        &mut pat,
        "/admin/plugins/guard/enable",
        enable_body(&review),
    )
    .await;
    assert_eq!(
        limited,
        StatusCode::FORBIDDEN,
        "X15: a limited actor enabled a version lacking what the plugin last enforced"
    );
    let full = post(
        &mut root,
        "/admin/plugins/guard/enable",
        enable_body(&review),
    )
    .await;
    assert_eq!(full, StatusCode::FOUND, "an administrator enables");
}

// ---------------------------------------------------------------------------------------
// W7 remainder

#[corlith_db::test]
async fn w7_a_rename_while_a_restricting_plugin_is_disabled_is_acknowledged_when_it_is_enabled(
    db: Db,
) {
    let (app, key) = site(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut pat = limited_administrator(&app).await;
    let mut root = login(&app, "root").await;
    install(ctx, &key, "1.0.0", &[ACCESS]).await;
    enable_as_operator(ctx, &[]).await.expect("enabled");
    disable_as_operator(ctx).await;
    let before = ctx.plugins.review(&name("guard")).await.expect("review");
    // The type-level hook is a dormant restriction: a warning names it.
    let renamed = corlith_kernel::subtype_rename::rename_subtype(
        ctx,
        &Actor::testing_operator(),
        &name("content"),
        &name("page"),
        name("sheet"),
    )
    .await;
    assert!(renamed.is_ok(), "{renamed:?}");
    let log = governance::audit_log(
        ctx,
        &governance::AuditQuery {
            action: Some("subtype.rename".to_owned()),
            limit: 5,
            ..governance::AuditQuery::default()
        },
    )
    .await
    .expect("log");
    assert!(
        log.entries[0].summary["warnings"]
            .as_array()
            .is_some_and(|warnings| warnings.iter().any(|w| w
                .as_str()
                .is_some_and(|w| w.contains("guard") && w.contains("type level")))),
        "W7: no warning about the disabled type-level restrictor: {:?}",
        log.entries[0].summary
    );
    let review = ctx.plugins.review(&name("guard")).await.expect("review");
    assert!(
        review
            .removed_restrictions
            .iter()
            .any(|item| item.contains("content.page") && item.contains("renamed")),
        "W7: enabling does not list the rename: {review:?}"
    );
    // The acknowledgement shown before the rename no longer suffices.
    let stale = enable_as_operator(ctx, &before.removed_restrictions).await;
    assert!(matches!(stale, Err(Error::Validation(_))), "{stale:?}");
    // Acknowledging it needs full authority.
    let limited = post(
        &mut pat,
        "/admin/plugins/guard/enable",
        enable_body(&review),
    )
    .await;
    assert_eq!(
        limited,
        StatusCode::FORBIDDEN,
        "W7: a limited actor acknowledged a structure change"
    );
    let full = post(
        &mut root,
        "/admin/plugins/guard/enable",
        enable_body(&review),
    )
    .await;
    assert_eq!(
        full,
        StatusCode::FOUND,
        "an administrator enables, acknowledging it"
    );
    assert!(
        ctx.plugins
            .review(&name("guard"))
            .await
            .expect("review")
            .removed_restrictions
            .is_empty(),
        "running it again clears the note"
    );
}

#[corlith_db::test]
async fn w7_deleting_a_field_is_refused_while_a_restricting_plugin_runs_and_noted_while_it_does_not(
    db: Db,
) {
    let (app, key) = site(db).await;
    let ctx = app.context();
    install(ctx, &key, "1.0.0", &[ACCESS]).await;
    enable_as_operator(ctx, &[]).await.expect("enabled");
    let article = ctx
        .subtypes
        .get(&name("content"), &name("article"))
        .await
        .expect("the article subtype");
    let mut without = article.clone();
    without.fields.retain(|field| field.name.as_str() != "body");
    assert!(
        without.fields.len() < article.fields.len(),
        "the article subtype has a body field"
    );
    let refused = ctx
        .entity_access
        .update_subtype(&Actor::testing_operator(), without.clone())
        .await;
    assert!(
        matches!(&refused, Err(Error::Conflict(message)) if message.contains("guard") && message.contains("`body`")),
        "W7: deleting a field of a subtype a running plugin restricts was not refused: {refused:?}"
    );
    assert!(
        ctx.subtypes
            .get(&name("content"), &name("article"))
            .await
            .expect("subtype")
            .fields
            .iter()
            .any(|field| field.name.as_str() == "body"),
        "nothing changed"
    );
    // A change that deletes no field is not refused.
    let mut relabelled = article.clone();
    relabelled.label = "Story".to_owned();
    ctx.entity_access
        .update_subtype(&Actor::testing_operator(), relabelled)
        .await
        .expect("a label change goes ahead");

    disable_as_operator(ctx).await;
    ctx.entity_access
        .update_subtype(&Actor::testing_operator(), without)
        .await
        .expect("with the plugin disabled, the field is deleted");
    let review = ctx.plugins.review(&name("guard")).await.expect("review");
    let note: Vec<&String> = review
        .removed_restrictions
        .iter()
        .filter(|item| item.contains("`body`"))
        .collect();
    assert_eq!(
        note.len(),
        1,
        "W7: enabling does not list the deleted field: {review:?}"
    );
    let refused = enable_as_operator(ctx, &[]).await;
    assert!(matches!(refused, Err(Error::Validation(_))), "{refused:?}");
    enable_as_operator(ctx, &review.removed_restrictions)
        .await
        .expect("enabled, acknowledging it");
}
