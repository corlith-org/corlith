//! Fourth review F2 and F9 through the admin interface: plugin trust and capability
//! consent are authority changes. Every plugin lifecycle and trust route is audited; a
//! plugin administrator confers on a plugin only what it holds itself; enabling and
//! approving need the password re-entered; every audit record names where it came from.

mod common;

use std::collections::BTreeSet;

use axum::body::Body;
use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::governance::{self, AuditQuery};
use corlith_kernel::{App, AppContext};
use corlith_plugin::testing::{example_guest, examples_dir};
use corlith_plugin::{Package, PluginStatus, generate_keypair};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};

const BOUNDARY: &str = "corlith-authority-boundary";

/// What the `guard` fixture requests: read and write on all content.
const GUARD_GRANT: [&str; 4] = [
    "kv",
    "config:read",
    "entity:read:content",
    "entity:write:content",
];

/// The `hostile` guest packaged as `guard`, requesting `capabilities`, signed by `key`.
fn guard_package(key: &SigningKey, capabilities: &[&str]) -> Vec<u8> {
    let manifest = format!(
        "id = \"guard\"\nname = \"Guard\"\nversion = \"1.0.0\"\napi_version = \"0.2\"\n\
         capabilities = [{}]\n\n[[hooks]]\nname = \"entity.content.access\"\n",
        capabilities
            .iter()
            .map(|c| format!("\"{c}\""))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let component = example_guest("hostile").unwrap_or_else(|error| panic!("{error}"));
    let mut package = Package::new(manifest.into_bytes(), component).expect("package");
    package.sign(key);
    package.to_archive().expect("archive")
}

/// The `hello` package at `version` requesting `capabilities`, signed by `key`.
fn hello_package(key: &SigningKey, version: &str, capabilities: &str) -> Vec<u8> {
    let manifest =
        std::fs::read_to_string(examples_dir().join("hello/plugin.toml")).expect("manifest");
    let manifest = manifest
        .replace("version = \"0.1.0\"", &format!("version = \"{version}\""))
        .replace(
            "capabilities = [\"log\", \"kv\"]",
            &format!("capabilities = [{capabilities}]"),
        );
    let wasm = example_guest("hello").unwrap_or_else(|error| panic!("{error}"));
    let mut package = Package::new(manifest.into_bytes(), wasm).expect("package");
    package.sign(key);
    package.to_archive().expect("archive")
}

async fn trusted_app(db: Db) -> (App, SigningKey, String) {
    let (key, public) = generate_keypair();
    let trusted = public.clone();
    let app = app_with(db, move |builder| {
        builder.settings(move |s| s.plugins.trusted_keys = vec![trusted])
    })
    .await;
    (app, key, public)
}

async fn upload(client: &mut TestClient, package: &[u8]) -> TestResponse {
    let mut body = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"package\"; filename=\"p.tar.gz\"\r\n\
         Content-Type: application/gzip\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(package);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    let request = corlith_http::testing::inertia(Method::POST, "/admin/plugins", client.version())
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header("referer", "http://localhost:8080/admin/plugins")
        .body(Body::from(body))
        .expect("request");
    client.send(request).await
}

async fn send_to(client: &mut TestClient, method: Method, path: &str, body: Value) -> TestResponse {
    send(client, method, path, body, "/admin/plugins").await
}

/// The listed plugin `id` as the plugins page shows it.
async fn listed(client: &mut TestClient, id: &str) -> Value {
    let page = page(client, "/admin/plugins", "Admin/Plugins/Index").await;
    page.props["plugins"]
        .as_array()
        .expect("plugins")
        .iter()
        .find(|plugin| plugin["id"] == json!(id))
        .cloned()
        .unwrap_or_else(|| panic!("{id} listed"))
}

async fn status_of(ctx: &AppContext, id: &str) -> PluginStatus {
    ctx.plugins
        .list()
        .await
        .expect("list")
        .into_iter()
        .find(|plugin| plugin.id.as_str() == id)
        .map(|plugin| plugin.status)
        .unwrap_or_else(|| panic!("{id} installed"))
}

/// Audit records whose action starts with `plugin.` (newest first).
async fn plugin_records(ctx: &AppContext) -> Vec<governance::AuditEntry> {
    governance::audit_log(
        ctx,
        &AuditQuery {
            action: Some("plugin.".into()),
            limit: 500,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit log")
    .entries
}

/// F2 exploit: a user holding only `plugin.administer` (and admin access) enables a
/// plugin with `entity:read:content` and `entity:write:content` — read and write on all
/// content, unpublished included, which the user does not hold. It must be refused, and
/// the plugin must not run.
#[corlith_db::test]
async fn f2_a_plugin_administrator_cannot_confer_what_it_does_not_hold(db: Db) {
    let (app, key, _) = trusted_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "plugin_admin", &["admin.access", "plugin.administer"]).await;
    user(ctx, "deputy", &["plugin_admin"]).await;
    let mut root = login(&app, "root").await;
    let response = upload(&mut root, &guard_package(&key, &GUARD_GRANT)).await;
    assert_eq!(response.status, StatusCode::FOUND, "{}", response.text());

    let mut deputy = login(&app, "deputy").await;
    let guard = listed(&mut deputy, "guard").await;
    let response = send_to(
        &mut deputy,
        Method::POST,
        "/admin/plugins/guard/enable",
        json!({
            "capabilities": GUARD_GRANT,
            "consent_sha256": guard["consent_sha256"],
            "password": PASSWORD,
        }),
    )
    .await;
    assert_ne!(
        status_of(ctx, "guard").await,
        PluginStatus::Enabled,
        "F2: a plugin administrator conferred entity:read:content and entity:write:content \
         it does not hold (response {})",
        response.status
    );
    assert!(
        response.status == StatusCode::FORBIDDEN || response.status == StatusCode::SEE_OTHER,
        "refused: {} {}",
        response.status,
        response.text()
    );
}

/// F2: what a plugin administrator holds it may confer: `log` and `kv` reach only the
/// plugin's own data, so a plugin asking for nothing more is enabled (with the password),
/// and audited as that user's change.
#[corlith_db::test]
async fn f2_a_plugin_administrator_confers_what_it_holds(db: Db) {
    let (app, key, _) = trusted_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "plugin_admin", &["admin.access", "plugin.administer"]).await;
    let deputy_user = user(ctx, "deputy", &["plugin_admin"]).await;
    let mut deputy = login(&app, "deputy").await;
    let response = upload(
        &mut deputy,
        &hello_package(&key, "0.1.0", "\"log\", \"kv\""),
    )
    .await;
    assert_eq!(response.status, StatusCode::FOUND, "{}", response.text());
    let hello = listed(&mut deputy, "hello").await;
    let response = send_to(
        &mut deputy,
        Method::POST,
        "/admin/plugins/hello/enable",
        json!({
            "capabilities": ["log", "kv"],
            "consent_sha256": hello["consent_sha256"],
            "password": PASSWORD,
        }),
    )
    .await;
    assert_redirect(&response, 302, "/admin/plugins");
    assert_eq!(status_of(ctx, "hello").await, PluginStatus::Enabled);
    let records = plugin_records(ctx).await;
    let enable = records
        .iter()
        .find(|record| record.action == "plugin.enable")
        .expect("the enable is audited");
    assert_eq!(enable.actor_id, Some(deputy_user.id.to_string()));
}

/// F2 exploit: an administrator's enable needs the password re-entered (step-up, as key
/// revocation does) and writes an audit record naming the granted capabilities.
#[corlith_db::test]
async fn f2_an_administrators_enable_needs_the_password_and_is_audited(db: Db) {
    let (app, key, _) = trusted_app(db).await;
    let ctx = app.context();
    let root_user = admin(ctx).await;
    let mut root = login(&app, "root").await;
    upload(&mut root, &guard_package(&key, &GUARD_GRANT)).await;
    let guard = listed(&mut root, "guard").await;
    let enable = |password: Option<&str>| {
        let mut body = json!({
            "capabilities": GUARD_GRANT,
            "consent_sha256": guard["consent_sha256"],
        });
        if let Some(password) = password {
            body["password"] = json!(password);
        }
        body
    };

    for missing in [None, Some(""), Some("not the password")] {
        let response = send_to(
            &mut root,
            Method::POST,
            "/admin/plugins/guard/enable",
            enable(missing),
        )
        .await;
        assert_ne!(
            status_of(ctx, "guard").await,
            PluginStatus::Enabled,
            "F2: enabled without the password re-entered ({missing:?})"
        );
        let errors = errors_after(&mut root, &response, "/admin/plugins").await;
        assert!(errors["password"].is_string(), "{errors}");
    }
    let response = send_to(
        &mut root,
        Method::POST,
        "/admin/plugins/guard/enable",
        enable(Some(PASSWORD)),
    )
    .await;
    assert_redirect(&response, 302, "/admin/plugins");
    assert_eq!(status_of(ctx, "guard").await, PluginStatus::Enabled);

    let records = plugin_records(ctx).await;
    let record = records
        .iter()
        .find(|record| record.action == "plugin.enable")
        .expect("F2: the enable wrote no audit record");
    assert_eq!(record.actor_id, Some(root_user.id.to_string()));
    let granted: BTreeSet<String> = record.summary["granted"]
        .as_array()
        .expect("granted capabilities recorded")
        .iter()
        .map(|c| c.as_str().expect("capability").to_owned())
        .collect();
    assert_eq!(
        granted,
        GUARD_GRANT.iter().map(|c| (*c).to_owned()).collect()
    );
}

/// The state-changing plugin routes the admin module declares, from its source (so a new
/// route fails the coverage test below until it is exercised there).
fn declared_plugin_routes() -> BTreeSet<(String, String)> {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs"),
    )
    .expect("admin routes");
    let mut routes = BTreeSet::new();
    for line in source.lines() {
        let line = line.trim();
        for method in ["post", "put", "delete", "patch", "any"] {
            if let Some(rest) = line.strip_prefix(&format!(".{method}(\""))
                && let Some((path, _)) = rest.split_once('"')
                && path.starts_with("/admin/plugins")
            {
                routes.insert((method.to_uppercase(), path.to_owned()));
            }
        }
    }
    routes
}

/// F2 exploit: no plugin lifecycle or trust route exists that is not audited. Every
/// state-changing `/admin/plugins` route the admin module declares is exercised and must
/// add at least one `plugin.*` audit record.
#[corlith_db::test]
async fn f2_every_plugin_route_is_audited(db: Db) {
    let (app, key, public) = trusted_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let mut exercised = BTreeSet::new();
    let mut seen = 0;

    // Each step: the route, what it sends, and the action its record must name.
    macro_rules! step {
        ($method:expr, $route:expr, $path:expr, $action:expr, $response:expr) => {{
            let response: TestResponse = $response;
            assert!(
                response.status.is_redirection(),
                "{} {}: {} {}",
                $method,
                $path,
                response.status,
                response.text()
            );
            let records = plugin_records(ctx).await;
            assert!(
                records.len() > seen,
                "F2: {} {} changed plugin trust without an audit record",
                $method,
                $path
            );
            assert!(
                records[..records.len() - seen]
                    .iter()
                    .any(|record| record.action == $action),
                "{} {}: expected a `{}` record, got {:?}",
                $method,
                $path,
                $action,
                records[..records.len() - seen]
                    .iter()
                    .map(|record| record.action.clone())
                    .collect::<Vec<_>>()
            );
            seen = records.len();
            exercised.insert(($method.to_owned(), $route.to_owned()));
        }};
    }

    step!(
        "POST",
        "/admin/plugins",
        "/admin/plugins",
        "plugin.install",
        upload(&mut root, &hello_package(&key, "0.1.0", "\"log\", \"kv\"")).await
    );
    step!(
        "PUT",
        "/admin/plugins/{id}/settings",
        "/admin/plugins/hello/settings",
        "plugin.settings",
        send_to(
            &mut root,
            Method::PUT,
            "/admin/plugins/hello/settings",
            json!({ "settings": { "greeting": "Hi" } }),
        )
        .await
    );
    let hello = listed(&mut root, "hello").await;
    step!(
        "POST",
        "/admin/plugins/{id}/enable",
        "/admin/plugins/hello/enable",
        "plugin.enable",
        send_to(
            &mut root,
            Method::POST,
            "/admin/plugins/hello/enable",
            json!({ "capabilities": ["log", "kv"], "consent_sha256": hello["consent_sha256"],
                    "password": PASSWORD }),
        )
        .await
    );
    // 0.2.0 asks for more: staged, then discarded.
    let wider = "\"log\", \"kv\", \"config:read\"";
    step!(
        "POST",
        "/admin/plugins",
        "/admin/plugins",
        "plugin.stage",
        upload(&mut root, &hello_package(&key, "0.2.0", wider)).await
    );
    step!(
        "POST",
        "/admin/plugins/{id}/reject",
        "/admin/plugins/hello/reject",
        "plugin.reject",
        send_to(
            &mut root,
            Method::POST,
            "/admin/plugins/hello/reject",
            json!({})
        )
        .await
    );
    // Staged again, then approved.
    upload(&mut root, &hello_package(&key, "0.2.0", wider)).await;
    seen = seen.max(plugin_records(ctx).await.len());
    let candidate = listed(&mut root, "hello").await["candidate"].clone();
    step!(
        "POST",
        "/admin/plugins/{id}/approve",
        "/admin/plugins/hello/approve",
        "plugin.approve",
        send_to(
            &mut root,
            Method::POST,
            "/admin/plugins/hello/approve",
            json!({ "version": candidate["version"], "capabilities": ["log", "kv", "config:read"],
                    "consent_sha256": candidate["consent_sha256"], "password": PASSWORD }),
        )
        .await
    );
    step!(
        "POST",
        "/admin/plugins/{id}/rollback",
        "/admin/plugins/hello/rollback",
        "plugin.rollback",
        send_to(
            &mut root,
            Method::POST,
            "/admin/plugins/hello/rollback",
            json!({})
        )
        .await
    );
    step!(
        "POST",
        "/admin/plugins/{id}/activate",
        "/admin/plugins/hello/activate",
        "plugin.activate",
        send_to(
            &mut root,
            Method::POST,
            "/admin/plugins/hello/activate",
            json!({ "version": "0.2.0", "password": PASSWORD }),
        )
        .await
    );
    step!(
        "POST",
        "/admin/plugins/{id}/disable",
        "/admin/plugins/hello/disable",
        "plugin.disable",
        send_to(
            &mut root,
            Method::POST,
            "/admin/plugins/hello/disable",
            json!({})
        )
        .await
    );
    step!(
        "DELETE",
        "/admin/plugins/{id}",
        "/admin/plugins/hello",
        "plugin.uninstall",
        send_to(&mut root, Method::DELETE, "/admin/plugins/hello", json!({})).await
    );
    // A restriction plugin is running when its publisher key is revoked: it is held.
    upload(&mut root, &guard_package(&key, &GUARD_GRANT)).await;
    let guard = listed(&mut root, "guard").await;
    send_to(
        &mut root,
        Method::POST,
        "/admin/plugins/guard/enable",
        json!({ "capabilities": GUARD_GRANT, "consent_sha256": guard["consent_sha256"],
                "password": PASSWORD }),
    )
    .await;
    seen = seen.max(plugin_records(ctx).await.len());
    step!(
        "POST",
        "/admin/plugins/keys/revoke",
        "/admin/plugins/keys/revoke",
        "plugin.key_revoked",
        send_to(
            &mut root,
            Method::POST,
            "/admin/plugins/keys/revoke",
            json!({ "key": public, "reason": "rotated", "password": PASSWORD }),
        )
        .await
    );
    // Held and still denying: recovered by naming its recorded contents digest.
    let guard = listed(&mut root, "guard").await;
    assert!(guard["held"].is_string(), "{guard}");
    let version = &guard["recoverable"][0];
    step!(
        "POST",
        "/admin/plugins/{id}/recover",
        "/admin/plugins/guard/recover",
        "plugin.recover",
        send_to(
            &mut root,
            Method::POST,
            "/admin/plugins/guard/recover",
            json!({ "version": version["version"], "contents_sha256": version["contents_sha256"],
                    "accept_removed": version["removes"], "reason": "incident",
                    "password": PASSWORD }),
        )
        .await
    );

    assert!(seen >= exercised.len(), "at least one record per route");
    assert_eq!(
        exercised,
        declared_plugin_routes(),
        "every state-changing plugin route must be exercised (and audited) here"
    );
}

/// F2: content structure (subtype definitions) changes are audited too.
#[corlith_db::test]
async fn f2_subtype_definition_changes_are_audited(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let response = send(
        &mut root,
        Method::POST,
        "/admin/structure/content",
        json!({ "entity_type": "content", "name": "event", "label": "Event", "description": "", "fields": [] }),
        "/admin/structure/content/new",
    )
    .await;
    assert!(response.status.is_redirection(), "{}", response.text());
    let response = send(
        &mut root,
        Method::PUT,
        "/admin/structure/content/event",
        json!({ "entity_type": "content", "name": "event", "label": "Events", "description": "Dated", "fields": [] }),
        "/admin/structure/content/event/edit",
    )
    .await;
    assert!(response.status.is_redirection(), "{}", response.text());
    let log = governance::audit_log(
        ctx,
        &AuditQuery {
            action: Some("subtype.".into()),
            limit: 10,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log");
    let actions: Vec<&str> = log
        .entries
        .iter()
        .filter(|e| e.target == "content.event")
        .map(|e| e.action.as_str())
        .collect();
    assert_eq!(
        actions,
        ["subtype.update", "subtype.create"],
        "F2: subtype definition changes are not audited"
    );
}

/// F9 exploit: each audit record names the client address and the session (as a digest,
/// never the session id itself) of a request-path change.
#[corlith_db::test]
async fn f9_audit_records_carry_the_address_and_session(db: Db) {
    let (app, key, _) = trusted_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    upload(&mut root, &hello_package(&key, "0.1.0", "\"log\", \"kv\"")).await;
    let log = governance::audit_log(
        ctx,
        &AuditQuery {
            limit: 10,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log");
    let newest = serde_json::to_value(&log.entries[0]).expect("json");
    // The test client has no peer address, so the field is present but empty here; with
    // connection information it holds the client address (`client::request_client_ip`).
    assert!(
        newest.get("ip").is_some(),
        "F9: the audit record holds no client address: {newest}"
    );
    let session = newest
        .get("session")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("F9: the audit record holds no session: {newest}"));
    assert_eq!(session.len(), 16, "a short digest, not the id: {session}");
}
