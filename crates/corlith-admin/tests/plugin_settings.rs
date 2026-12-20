//! Plugin settings: the admin form stores each value only when it suits the plugin's
//! declaration, and a configuration import is held to the same check.

mod common;

use std::io::Write as _;

use axum::body::Body;
use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::Result;
use corlith_db::Db;
use corlith_entity::ImportSummary;
use corlith_http::testing::TestClient;
use corlith_kernel::AppContext;
use corlith_kernel::config_transfer::{ConfigArchive, Documents, read_archive};
use corlith_kernel::governance::{self, Actor, Source};
use corlith_plugin::Package;
use corlith_plugin::testing::{example_guest, examples_dir};
use flate2::Compression;
use flate2::write::GzEncoder;
use serde_json::{Value, json};

const SETTINGS: &str = "/admin/plugins/hello/settings";

/// An import by the command-line operator, through the gate (`dry_run`: a preview).
async fn import_as_operator(
    ctx: &AppContext,
    archive: &ConfigArchive,
    dry_run: bool,
) -> Result<ImportSummary> {
    let actor = Actor::testing_operator().via(Source::Import);
    governance::import_config(ctx, &actor, Documents::from_archive(archive)?, dry_run).await
}

async fn preview(ctx: &AppContext, archive: &ConfigArchive) -> Result<ImportSummary> {
    import_as_operator(ctx, archive, true).await
}

async fn import(ctx: &AppContext, archive: &ConfigArchive) -> Result<ImportSummary> {
    import_as_operator(ctx, archive, false).await
}

fn hello() -> Vec<u8> {
    let manifest = std::fs::read(examples_dir().join("hello/plugin.toml")).expect("manifest");
    let component = example_guest("hello").unwrap_or_else(|error| panic!("{error}"));
    Package::new(manifest, component)
        .expect("package")
        .to_archive()
        .expect("archive")
}

fn archive(files: &[(&str, &str)]) -> Vec<u8> {
    let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (name, text) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(text.len() as u64);
        header.set_mode(0o644);
        header.set_path(name).expect("path");
        header.set_cksum();
        builder.append(&header, text.as_bytes()).expect("append");
    }
    let mut gz = builder.into_inner().expect("tar");
    gz.flush().expect("flush");
    gz.finish().expect("gzip")
}

async fn save(client: &mut TestClient, settings: Value) -> corlith_http::testing::TestResponse {
    let request = corlith_http::testing::inertia(Method::PUT, SETTINGS, client.version())
        .header("content-type", "application/json")
        .header("referer", "http://localhost:8080/admin/plugins")
        .body(Body::from(json!({ "settings": settings }).to_string()))
        .expect("request");
    client.send(request).await
}

fn greeting(page: &corlith_http::inertia::Page) -> Value {
    page.props["plugins"][0]["settings"]
        .as_array()
        .and_then(|settings| settings.iter().find(|s| s["name"] == "greeting"))
        .cloned()
        .expect("the greeting setting")
}

#[corlith_db::test]
async fn plugin_settings_are_checked_against_the_manifest(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|s| s.plugins.allow_unsigned = true)
    })
    .await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "visitor", &["admin.access"]).await;
    user(ctx, "plain", &["visitor"]).await;
    corlith_kernel::governance::plugins::install(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        &hello(),
    )
    .await
    .expect("installed");
    let mut client = login(&app, "root").await;

    let listed = page(&mut client, "/admin/plugins", "Admin/Plugins/Index").await;
    assert_eq!(
        greeting(&listed),
        json!({
            "name": "greeting", "title": "Greeting word", "description": "",
            "required": false, "set": true, "kind": "string", "value": "Hello",
        })
    );

    // A value of the declared type is stored.
    let response = save(&mut client, json!({ "greeting": "Howdy" })).await;
    assert_redirect(&response, 303, "/admin/plugins");
    assert_eq!(
        ctx.config.get("plugin.hello.greeting").await.expect("get"),
        Some(json!("Howdy"))
    );
    let listed = page(&mut client, "/admin/plugins", "Admin/Plugins/Index").await;
    assert_eq!(greeting(&listed)["value"], json!("Howdy"));

    // A wrong type, or a key the plugin does not declare, is refused; nothing is written.
    for (body, key) in [
        (json!({ "greeting": 5 }), "settings.greeting"),
        (json!({ "greeting": "Hi", "volume": 11 }), "settings.volume"),
    ] {
        let response = save(&mut client, body).await;
        let errors = errors_after(&mut client, &response, "/admin/plugins").await;
        assert!(errors[key].is_string(), "{key}: {errors}");
        assert_eq!(
            ctx.config.get("plugin.hello.greeting").await.expect("get"),
            Some(json!("Howdy"))
        );
    }

    // `null` reverts to the default.
    let response = save(&mut client, json!({ "greeting": null })).await;
    assert_redirect(&response, 303, "/admin/plugins");
    assert_eq!(
        ctx.config.get("plugin.hello.greeting").await.expect("get"),
        None
    );
    let listed = page(&mut client, "/admin/plugins", "Admin/Plugins/Index").await;
    assert_eq!(greeting(&listed)["value"], json!("Hello"));

    // Only plugin administrators may change them.
    let mut plain = login(&app, "plain").await;
    let response = save(&mut plain, json!({ "greeting": "Yo" })).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);

    // A configuration import is held to the same check (preview and apply alike).
    let bad = read_archive(&archive(&[("plugin.hello.greeting.yml", "5\n")])).expect("archive");
    for refused in [
        preview(ctx, &bad).await.expect_err("preview"),
        import(ctx, &bad).await.expect_err("import"),
    ] {
        assert!(
            refused.to_string().contains("plugin.hello.greeting"),
            "{refused}"
        );
    }
    let unknown = read_archive(&archive(&[("plugin.hello.volume.yml", "11\n")])).expect("archive");
    assert!(preview(ctx, &unknown).await.is_err());
    assert_eq!(
        ctx.config.get("plugin.hello.greeting").await.expect("get"),
        None
    );
    let good =
        read_archive(&archive(&[("plugin.hello.greeting.yml", "Salut\n")])).expect("archive");
    import(ctx, &good).await.expect("imported");
    assert_eq!(
        ctx.config.get("plugin.hello.greeting").await.expect("get"),
        Some(json!("Salut"))
    );
}

/// A secret setting is shown as `REDACTED` on the plugins page, and `REDACTED` sent back —
/// by the form or in an import — keeps the stored value.
#[corlith_db::test]
async fn secret_settings_are_redacted_and_kept(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|s| s.plugins.allow_unsigned = true)
    })
    .await;
    let ctx = app.context();
    admin(ctx).await;
    corlith_kernel::governance::plugins::install(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        &hello(),
    )
    .await
    .expect("installed");
    ctx.config.mark_secret("plugin.hello.greeting");
    let mut client = login(&app, "root").await;
    let response = save(&mut client, json!({ "greeting": "Psst" })).await;
    assert_redirect(&response, 303, "/admin/plugins");
    let listed = page(&mut client, "/admin/plugins", "Admin/Plugins/Index").await;
    assert_eq!(greeting(&listed)["value"], json!(corlith_entity::REDACTED));
    assert!(
        !serde_json::to_string(&listed.props)
            .expect("json")
            .contains("Psst")
    );

    let response = save(&mut client, json!({ "greeting": corlith_entity::REDACTED })).await;
    assert_redirect(&response, 303, "/admin/plugins");
    let redacted = format!("'{}'\n", corlith_entity::REDACTED);
    let back =
        read_archive(&archive(&[("plugin.hello.greeting.yml", &redacted)])).expect("archive");
    import(ctx, &back).await.expect("imported");
    assert_eq!(
        ctx.config.get("plugin.hello.greeting").await.expect("get"),
        Some(json!("Psst")),
        "the stored secret is kept"
    );
}
