//! Security-critical plugins and publisher keys in the admin (review N2/T2 follow-up):
//! the plugins page shows which plugins are security-critical, which are held (still
//! denying in their place) and what disabling or uninstalling one removes; the server
//! refuses to disable or uninstall one unless every restriction it removes is confirmed;
//! administrators (only) revoke a publisher key with their password, through the
//! authority gate, audited — and the plugins it signed are held, still denying.

mod common;

use std::collections::BTreeSet;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::Identifier;
use corlith_db::Db;
use corlith_http::testing::TestClient;
use corlith_kernel::App;
use corlith_plugin::testing::example_guest;
use corlith_plugin::{Capability, Package, generate_keypair};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};

const GRANT: [&str; 3] = ["kv", "entity:read:content", "entity:write:content"];

/// A restriction plugin (the `hostile` guest's spy on `entity.content.access`), signed.
fn guard_package(key: &SigningKey) -> Vec<u8> {
    let manifest = format!(
        "id = \"guard\"\nname = \"Guard\"\nversion = \"1.0.0\"\napi_version = \"0.3\"\n\
         capabilities = [{}]\n\n[[hooks]]\nname = \"entity.content.access\"\n",
        GRANT.map(|c| format!("\"{c}\"")).join(", ")
    );
    let component = example_guest("hostile").unwrap_or_else(|error| panic!("{error}"));
    let mut package = Package::new(manifest.into_bytes(), component).expect("package");
    package.sign(key);
    package.to_archive().expect("archive")
}

fn guard() -> Identifier {
    Identifier::new("guard").expect("id")
}

async fn site(db: Db) -> (App, SigningKey, String) {
    let (key, public) = generate_keypair();
    let trusted = public.clone();
    let app = app_with(db, move |builder| {
        builder.settings(|s| s.plugins.trusted_keys = vec![trusted])
    })
    .await;
    let ctx = app.context();
    corlith_kernel::governance::plugins::install(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        &guard_package(&key),
    )
    .await
    .expect("installed");
    let review = ctx.plugins.review(&guard()).await.expect("review");
    let granted: BTreeSet<Capability> = GRANT
        .iter()
        .map(|c| c.parse().expect("capability"))
        .collect();
    corlith_kernel::governance::plugins::enable(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &guard(),
        granted,
        &review.consent_sha256,
        &[],
    )
    .await
    .expect("enabled");
    (app, key, public)
}

/// The confirmation body for `restrictions`, bound to the version and consent digest the
/// page showed for `info`.
fn confirmation(info: &Value, restrictions: Value) -> Value {
    json!({
        "confirm_version": info["removal_version"],
        "confirm_consent_sha256": info["removal_consent_sha256"],
        "confirm_restrictions": restrictions,
        "password": PASSWORD,
    })
}

async fn guard_info(client: &mut TestClient) -> Value {
    let listed = common::plugins(client).await;
    listed.props["plugins"]
        .as_array()
        .expect("plugins")
        .iter()
        .find(|plugin| plugin["id"] == json!("guard"))
        .cloned()
        .expect("guard listed")
}

#[corlith_db::test]
async fn a_security_critical_plugin_is_removed_only_with_every_restriction_confirmed(db: Db) {
    let (app, _key, _public) = site(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;

    let info = guard_info(&mut client).await;
    assert_eq!(info["security_critical"], json!(true), "{info}");
    assert_eq!(info["held"], Value::Null);
    let removal: Vec<String> =
        serde_json::from_value(info["removal"].clone()).expect("removal items");
    assert!(!removal.is_empty(), "{info}");
    assert!(
        removal.iter().any(|item| item.contains("access")),
        "{removal:?}"
    );
    assert!(
        info["disable_warning"]
            .as_str()
            .is_some_and(|warning| warning.contains("removes these restrictions")),
        "{info}"
    );

    // Without the confirmation, a partial one, or a wrong one: refused, still running.
    for confirm in [
        json!([]),
        json!(["something else"]),
        json!(removal[..removal.len() - 1]),
    ] {
        for (method, path) in [
            (Method::POST, "/admin/plugins/guard/disable"),
            (Method::DELETE, "/admin/plugins/guard"),
        ] {
            let response = send(
                &mut client,
                method.clone(),
                path,
                confirmation(&info, confirm.clone()),
                "/admin/plugins",
            )
            .await;
            let errors = refused_with(&mut client, &response).await;
            assert!(
                errors["confirm_restrictions"]
                    .as_str()
                    .is_some_and(|message| removal.iter().all(|item| message.contains(item))),
                "{method} {path} {confirm}: {errors}"
            );
            let listed = ctx.plugins.list().await.expect("list");
            assert!(listed[0].active, "{method} {path} {confirm}: removed");
        }
    }
    // A bodiless uninstall (the old client) is refused the same way.
    let request =
        corlith_http::testing::inertia(Method::DELETE, "/admin/plugins/guard", client.version())
            .header("referer", "http://localhost:8080/admin/plugins")
            .body(axum::body::Body::empty())
            .expect("request");
    let response = client.send(request).await;
    let errors = refused_with(&mut client, &response).await;
    // Removing a restriction needs the password first (fifth review V3), then the confirmation.
    assert!(
        errors["password"].is_string() || errors["confirm_restrictions"].is_string(),
        "{errors}"
    );
    assert!(ctx.plugins.list().await.expect("list")[0].active, "removed");

    // Every restriction confirmed: disabled.
    let response = send(
        &mut client,
        Method::POST,
        "/admin/plugins/guard/disable",
        confirmation(&info, json!(removal)),
        "/admin/plugins",
    )
    .await;
    assert_done(&response, "/admin/plugins/guard");
    assert!(!ctx.plugins.list().await.expect("list")[0].active);
    // And uninstalled the same way.
    let response = send(
        &mut client,
        Method::DELETE,
        "/admin/plugins/guard",
        confirmation(&info, json!(removal)),
        "/admin/plugins",
    )
    .await;
    assert_done(&response, "/admin/plugins");
    assert!(ctx.plugins.list().await.expect("list").is_empty());
}

#[corlith_db::test]
async fn an_ordinary_plugin_needs_no_restriction_confirmation(db: Db) {
    let (key, public) = generate_keypair();
    let app = app_with(db, move |builder| {
        builder.settings(|s| s.plugins.trusted_keys = vec![public])
    })
    .await;
    let ctx = app.context();
    admin(ctx).await;
    let manifest = std::fs::read(corlith_plugin::testing::examples_dir().join("hello/plugin.toml"))
        .expect("manifest");
    let mut package =
        Package::new(manifest, example_guest("hello").expect("hello")).expect("package");
    package.sign(&key);
    corlith_kernel::governance::plugins::install(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        &package.to_archive().expect("archive"),
    )
    .await
    .expect("installed");
    let mut client = login(&app, "root").await;
    let listed = common::plugins(&mut client).await;
    assert_eq!(
        listed.props["plugins"][0]["security_critical"],
        json!(false)
    );
    assert_eq!(listed.props["plugins"][0]["removal"], json!([]));
    let request =
        corlith_http::testing::inertia(Method::DELETE, "/admin/plugins/hello", client.version())
            .header("referer", "http://localhost:8080/admin/plugins")
            .body(axum::body::Body::empty())
            .expect("request");
    let response = client.send(request).await;
    assert_done(&response, "/admin/plugins");
    assert!(ctx.plugins.list().await.expect("list").is_empty());
}

#[corlith_db::test]
async fn administrators_revoke_a_publisher_key_and_its_plugins_keep_denying(db: Db) {
    let (app, key, public) = site(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    role(ctx, "plugin_admin", &["admin.access", "plugin.administer"]).await;
    user(ctx, "pam", &["plugin_admin"]).await;
    let story = article(ctx, "Story", true, Some(&root)).await;
    let path = format!("/content/{}", story.id);
    assert_eq!(
        visitor(&app).await.inertia_get(&path).await.status,
        StatusCode::OK,
        "the guard allows"
    );

    let mut client = login(&app, "root").await;
    let listed = common::plugins(&mut client).await;
    // The site's own key, beside the one of Corlith's own plugins that comes with every site.
    let key_of = |keys: &Value| -> Value {
        let keys = keys.as_array().expect("keys").clone();
        assert_eq!(keys.len(), 2, "{keys:?}");
        assert_eq!(
            keys.iter().filter(|k| k["official"] == json!(true)).count(),
            1
        );
        let own: Vec<_> = keys
            .into_iter()
            .filter(|k| k["key"] == json!(public))
            .collect();
        assert_eq!(own.len(), 1, "{own:?}");
        own[0].clone()
    };
    let own = key_of(&listed.props["publisher_keys"]);
    assert_eq!(own["official"], json!(false));
    assert_eq!(own["trusted"], json!(true));
    assert_eq!(own["revoked"], Value::Null);

    // A plugin administrator who is not an administrator cannot revoke.
    let mut pam = login(&app, "pam").await;
    let response = send(
        &mut pam,
        Method::POST,
        "/admin/plugins/keys/revoke",
        json!({ "key": public, "reason": "compromised", "password": PASSWORD }),
        "/admin/plugins",
    )
    .await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    // Without the password, or with a wrong one, or without a reason: refused.
    for (body, field) in [
        (
            json!({ "key": public, "reason": "compromised" }),
            "password",
        ),
        (
            json!({ "key": public, "reason": "compromised", "password": "nope" }),
            "password",
        ),
        (
            json!({ "key": public, "reason": " ", "password": PASSWORD }),
            "reason",
        ),
        (
            json!({ "key": "abc", "reason": "compromised", "password": PASSWORD }),
            "key",
        ),
    ] {
        let response = send(
            &mut client,
            Method::POST,
            "/admin/plugins/keys/revoke",
            body.clone(),
            "/admin/plugins",
        )
        .await;
        let errors = refused_with(&mut client, &response).await;
        assert!(errors[field].is_string(), "{body}: {errors}");
    }
    assert!(ctx.plugins.revoked_keys().await.expect("keys").is_empty());

    let response = send(
        &mut client,
        Method::POST,
        "/admin/plugins/keys/revoke",
        json!({ "key": public, "reason": "key compromised", "password": PASSWORD }),
        "/admin/plugins",
    )
    .await;
    assert_done(&response, "/admin/plugins");
    let flash = flash_after(&mut client, &response).await;
    assert!(
        flash.iter().any(|m| m.contains("Stopped: guard")),
        "{flash:?}"
    );

    // Held: not running, its restriction denies in its place.
    let info = guard_info(&mut client).await;
    assert_eq!(info["active"], json!(false), "{info}");
    assert!(
        info["held"]
            .as_str()
            .is_some_and(|why| why.contains("revoked")),
        "{info}"
    );
    assert_eq!(
        visitor(&app).await.inertia_get(&path).await.status,
        StatusCode::NOT_FOUND,
        "a held restriction keeps denying"
    );
    let listed = common::plugins(&mut client).await;
    assert_eq!(
        key_of(&listed.props["publisher_keys"])["revoked"],
        json!("key compromised")
    );
    // Audited through the gate.
    let audit = page(
        &mut client,
        "/admin/audit?action=plugin.",
        "Admin/Audit/Index",
    )
    .await;
    let text = Value::Object(audit.props.clone()).to_string();
    assert!(text.contains("plugin.key_revoked"), "{text}");
    // Nothing it signs installs again.
    let again = corlith_kernel::governance::plugins::install(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        &guard_package(&key),
    )
    .await;
    assert!(
        again.is_err() || again.as_ref().is_ok_and(|p| !p.active),
        "{again:?}"
    );
    // Removing it still needs every restriction confirmed.
    let removal: Vec<String> = serde_json::from_value(info["removal"].clone()).expect("removal");
    assert!(!removal.is_empty());
    let response = send(
        &mut client,
        Method::POST,
        "/admin/plugins/guard/disable",
        confirmation(&info, json!(removal)),
        "/admin/plugins",
    )
    .await;
    assert_done(&response, "/admin/plugins/guard");
    assert_eq!(
        visitor(&app).await.inertia_get(&path).await.status,
        StatusCode::OK,
        "disabled: its restriction is gone"
    );
}

/// The validation errors after a refused request (POST redirects with 302, PUT and
/// DELETE with 303).
async fn refused_with(
    client: &mut TestClient,
    response: &corlith_http::testing::TestResponse,
) -> Value {
    assert!(
        [StatusCode::FOUND, StatusCode::SEE_OTHER].contains(&response.status),
        "not a redirect: {} {}",
        response.status,
        response.text()
    );
    assert_eq!(response.location(), Some("/admin/plugins"));
    client.inertia_get("/admin/plugins").await.page().props["errors"].clone()
}

/// The change was made, and the page it leads to is `to`.
fn assert_done(response: &corlith_http::testing::TestResponse, to: &str) {
    assert!(
        [StatusCode::FOUND, StatusCode::SEE_OTHER].contains(&response.status),
        "not a redirect: {} {}",
        response.status,
        response.text()
    );
    assert_eq!(response.location(), Some(to));
}
