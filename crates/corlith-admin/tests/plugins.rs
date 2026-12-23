//! Plugins end to end with the real `hello` guest (built for `wasm32-wasip2`): upload →
//! consent → its hook alters every page → its page renders and its form works → disable →
//! uninstall; plus refusal of unsigned packages and of grants the manifest did not request.

mod common;

use axum::body::Body;
use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_http::testing::{TestClient, TestResponse, assert_inertia_component};
use corlith_kernel::App;
use corlith_plugin::{Package, generate_keypair};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};

use corlith_plugin::testing::examples_dir;

/// The `hello` component (the shared guest build helper compiles the examples once).
fn hello_wasm() -> Vec<u8> {
    corlith_plugin::testing::example_guest("hello").unwrap_or_else(|error| panic!("{error}"))
}

fn hello_package(key: Option<&SigningKey>) -> Vec<u8> {
    hello_package_with(key, "")
}

/// The `hello` package with `extra` appended to its manifest.
fn hello_package_with(key: Option<&SigningKey>, extra: &str) -> Vec<u8> {
    let mut manifest = std::fs::read(examples_dir().join("hello/plugin.toml")).expect("manifest");
    manifest.extend_from_slice(extra.as_bytes());
    let mut package = Package::new(manifest, hello_wasm()).expect("valid package");
    if let Some(key) = key {
        package.sign(key);
    }
    package.to_archive().expect("archive")
}

/// The enable body the consent dialog sends: the grant and the consent digest (package
/// and signer) the page showed.
async fn consent(client: &mut TestClient, id: &str, capabilities: Value) -> Value {
    let listed = common::plugins(client).await;
    let digest = listed.props["plugins"]
        .as_array()
        .expect("plugins")
        .iter()
        .find(|plugin| plugin["id"] == json!(id))
        .map(|plugin| plugin["consent_sha256"].clone())
        .unwrap_or_else(|| panic!("{id} listed"));
    json!({ "capabilities": capabilities, "consent_sha256": digest, "password": PASSWORD })
}

/// The approve body the candidate's consent dialog sends.
async fn approval(client: &mut TestClient, id: &str, capabilities: Value) -> Value {
    let listed = common::plugins(client).await;
    let candidate = listed.props["plugins"]
        .as_array()
        .expect("plugins")
        .iter()
        .find(|plugin| plugin["id"] == json!(id))
        .map(|plugin| plugin["candidate"].clone())
        .unwrap_or_else(|| panic!("{id} listed"));
    json!({
        "version": candidate["version"],
        "capabilities": capabilities,
        "consent_sha256": candidate["consent_sha256"],
        "password": PASSWORD,
    })
}

const BOUNDARY: &str = "corlith-test-boundary";

async fn upload(client: &mut TestClient, package: &[u8]) -> TestResponse {
    let mut body = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"package\"; filename=\"hello.tar.gz\"\r\n\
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

async fn trusted_app(db: Db) -> (App, SigningKey) {
    let (key, public) = generate_keypair();
    let app = app_with(db, move |builder| {
        builder.settings(|s| s.plugins.trusted_keys = vec![public])
    })
    .await;
    (app, key)
}

fn plugin(page: &corlith_http::inertia::Page) -> Value {
    page.props["plugins"][0].clone()
}

#[corlith_db::test]
async fn hello_plugin_lifecycle(db: Db) {
    let (app, key) = trusted_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "visitor", &["admin.access"]).await;
    user(ctx, "plain", &["visitor"]).await;
    let mut client = login(&app, "root").await;

    let empty = common::plugins(&mut client).await;
    // Which files were changed is told after the page.
    assert_eq!(empty.deferred_props["files"], ["modified"]);
    assert_props(
        &empty,
        &[
            "plugins",
            "allow_unsigned",
            "max_upload_bytes",
            "publisher_keys",
            "chosen_formats",
            "connections",
            "ledger_authenticated",
            "ledger_adoption_pending",
            "ledger_problem",
            "ledger_key",
            "plugin_news",
            "browse",
        ],
    );
    assert_eq!(empty.props["plugins"], json!([]));
    // No ledger key in these settings: the page says the ledger is not authenticated.
    assert_eq!(empty.props["ledger_authenticated"], json!(false));
    assert_eq!(empty.props["ledger_adoption_pending"], json!(false));
    assert_eq!(empty.props["ledger_problem"], json!(null));
    assert_eq!(empty.props["ledger_key"], json!(null));
    // A catalogue can be browsed; nobody has opened it, so nothing is known of updates.
    assert_eq!(empty.props["browse"], json!(true));
    assert_eq!(empty.props["plugin_news"], json!(null));
    assert_eq!(empty.props["allow_unsigned"], json!(false));

    // Upload: installed, not running.
    let response = upload(&mut client, &hello_package(Some(&key))).await;
    assert_redirect(&response, 302, "/admin/plugins/hello");
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Installed Hello 0.1.0."]
    );
    let listed = common::plugins(&mut client).await;
    let info = plugin(&listed);
    assert_keys(
        &info,
        &[
            "id",
            "name",
            "version",
            "description",
            "author",
            "status",
            "active",
            "trust",
            "integrity",
            "api_version",
            "deprecations",
            "capabilities",
            "routes",
            "requires",
            "dependents",
            "versions",
            "manifest_sha256",
            "consent_sha256",
            "hooks",
            "permissions",
            "declarations",
            "notable_declarations",
            "records",
            "declared_routes",
            "settings",
            "publisher_change",
            "sbom_components",
            "suspended",
            "storage",
            "candidate",
            "security_critical",
            "held",
            "removal",
            "disable_warning",
            "removal_version",
            "removal_consent_sha256",
            "removed_restrictions",
            "recoverable",
        ],
    );
    // hello restricts nothing: no confirmation is needed to remove it.
    assert_eq!(info["security_critical"], json!(false));
    assert_eq!(info["removal"], json!([]));
    // The consent screen's facts come from the plugin manager's review.
    assert_eq!(info["manifest_sha256"].as_str().map(str::len), Some(64));
    assert_eq!(info["consent_sha256"].as_str().map(str::len), Some(64));
    assert_ne!(info["consent_sha256"], info["manifest_sha256"]);
    assert_eq!(info["candidate"], Value::Null);
    assert_eq!(info["hooks"][0]["name"], json!("page.props"));
    assert!(
        !info["hooks"][0]["description"]
            .as_str()
            .expect("text")
            .is_empty(),
        "{info}"
    );
    assert_eq!(info["hooks"][0]["problem"], Value::Null);
    assert_eq!(
        info["permissions"][1],
        json!({ "id": "plugin.hello.greet", "title": "Change the greeting",
                "description": "Set the name the plugin greets on every page.", "restricted": false })
    );
    assert_eq!(
        info["declared_routes"][1],
        json!({ "audience": "admin", "method": "POST", "path": "/plugins/hello/greet", "permission": "plugin.hello.greet" })
    );
    assert_eq!(
        info["settings"],
        json!([{ "name": "greeting", "title": "Greeting word", "description": "", "required": false,
                 "set": true, "kind": "string", "value": "Hello", "options": [] }])
    );
    assert_eq!(info["publisher_change"], Value::Null);
    assert_eq!(info["sbom_components"], Value::Null);
    assert_eq!(info["suspended"], json!(false));
    assert_eq!(
        info["storage"],
        json!({ "keys": 0, "bytes": 0, "max_keys": 10000, "max_bytes": 8388608 })
    );
    assert_eq!(info["capabilities"][0]["sensitive"], json!(false));
    // What sums up the folded parts of the review, and nothing there to read unasked.
    assert_eq!(info["records"], json!({ "kinds": 0, "personal": 0 }));
    assert_eq!(info["notable_declarations"], json!([]));
    // Consent given for another manifest never enables this one.
    let response = send(
        &mut client,
        Method::POST,
        "/admin/plugins/hello/enable",
        json!({ "capabilities": ["log", "kv"], "consent_sha256": "0".repeat(64),
                "password": PASSWORD }),
        "/admin/plugins",
    )
    .await;
    let errors = errors_after(&mut client, &response, "/admin/plugins").await;
    assert!(errors["plugin"].is_string(), "{errors}");
    let response = send(
        &mut client,
        Method::POST,
        "/admin/plugins/hello/enable",
        json!({ "capabilities": ["log", "kv"] }),
        "/admin/plugins",
    )
    .await;
    errors_after(&mut client, &response, "/admin/plugins").await;
    let listed = common::plugins(&mut client).await;
    assert_eq!(plugin(&listed)["status"], json!("installed"), "not enabled");
    assert_eq!(info["status"], json!("installed"));
    assert_eq!(info["active"], json!(false));
    assert_eq!(info["trust"], json!("trusted"));
    assert_eq!(info["integrity"], json!("intact"));
    assert_eq!(info["api_version"], json!("0.3"));
    assert_eq!(info["deprecations"], json!([]));
    assert_eq!(info["requires"], json!([]));
    assert_eq!(info["dependents"], json!([]));
    assert_eq!(
        info["versions"],
        json!([{ "version": "0.1.0", "current": true, "previous": false, "trust": "trusted", "granted": [], "removes": [] }])
    );
    assert_eq!(
        info["routes"],
        json!([{ "path": "/plugins/hello/", "label": "Hello" }])
    );
    assert_eq!(
        info["capabilities"],
        json!([
            { "id": "log", "description": "Write messages to the site log.", "sensitive": false, "weight": "own", "granted": false },
            { "id": "kv", "description": "Store and read its own private key/value data.", "sensitive": false, "weight": "own", "granted": false }
        ])
    );
    let home = page(&mut client, "/admin", "Admin/Dashboard").await;
    assert!(home.props.get("hello").is_none());
    assert_eq!(home.props["stats"]["plugins"], json!(1));
    assert_eq!(
        client.inertia_get("/plugins/hello/").await.status,
        StatusCode::NOT_FOUND
    );

    // Consent: a grant the manifest did not request is refused; so is an incomplete one.
    let referer = "/admin/plugins";
    for granted in [
        json!(["log", "kv", "http:fetch:evil.example"]),
        json!(["log"]),
        json!(["not a capability"]),
    ] {
        let body = consent(&mut client, "hello", granted.clone()).await;
        let response = send(
            &mut client,
            Method::POST,
            "/admin/plugins/hello/enable",
            body,
            referer,
        )
        .await;
        let errors = errors_after(&mut client, &response, referer).await;
        assert_eq!(
            keys(&errors).into_iter().collect::<Vec<_>>(),
            ["capabilities"],
            "{granted}"
        );
    }
    let body = consent(&mut client, "hello", json!(["log", "kv"])).await;
    let response = send(
        &mut client,
        Method::POST,
        "/admin/plugins/hello/enable",
        body,
        referer,
    )
    .await;
    assert_redirect(&response, 302, "/admin/plugins/hello");
    let listed = common::plugins(&mut client).await;
    assert_eq!(plugin(&listed)["status"], json!("enabled"));
    assert!(ctx.permissions.contains("plugin.hello.view"));

    // Its `page.props` hook now adds a prop to every page.
    let home = page(&mut client, "/admin", "Admin/Dashboard").await;
    assert_eq!(home.props["hello"], json!("Hello, world!"));

    // Its page renders, gated by the manifest route's permission.
    let rendered = page(&mut client, "/plugins/hello/", "Admin/Plugins/Page").await;
    assert_props(&rendered, &["plugin", "document", "hello"]);
    assert_eq!(
        rendered.props["plugin"],
        json!({ "id": "hello", "name": "Hello" })
    );
    assert_eq!(rendered.props["document"]["title"], json!("Hello"));
    let visits = ctx
        .kv
        .namespace(name("plugin_hello"))
        .get("visits")
        .await
        .expect("kv");
    assert_eq!(visits, Some(json!("1")), "stored through the kernel host");
    let listed = common::plugins(&mut client).await;
    assert_eq!(plugin(&listed)["storage"]["keys"], json!(1), "usage shown");
    assert!(plugin(&listed)["storage"]["bytes"].as_u64().expect("bytes") > 0);
    assert_redirect(
        &client.inertia_get("/plugins/hello").await,
        302,
        "/plugins/hello/",
    );

    let ticket = rendered.props["document"]["body"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|node| node["ticket"].as_str())
        .expect("the form's ticket");
    // Its form posts JSON (as the Inertia client does); the host hands it over as a form.
    let response = send(
        &mut client,
        Method::POST,
        "/plugins/hello/greet",
        json!({ "name": "Ada", "_ticket": ticket }),
        "/plugins/hello/",
    )
    .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let saved = assert_inertia_component(&response, "Admin/Plugins/Page");
    assert_eq!(saved.props["document"]["title"], json!("Saved"));
    let home = page(&mut client, "/admin", "Admin/Dashboard").await;
    assert_eq!(home.props["hello"], json!("Hello, Ada!"));
    // A guest-side rejection of the input (`invalid`) is a form error: back to the plugin
    // page with the guest's message under `form`, not a 500 page.
    let response = send(
        &mut client,
        Method::POST,
        "/plugins/hello/greet",
        json!({ "name": "", "_ticket": ticket }),
        "/plugins/hello/",
    )
    .await;
    let errors = errors_after(&mut client, &response, "/plugins/hello/").await;
    assert_eq!(
        keys(&errors).into_iter().collect::<Vec<_>>(),
        [corlith_plugin::FORM_ERROR_FIELD]
    );
    assert_eq!(
        errors[corlith_plugin::FORM_ERROR_FIELD],
        json!("name is required (at most 64 bytes)")
    );
    let home = page(&mut client, "/admin", "Admin/Dashboard").await;
    assert_eq!(
        home.props["hello"],
        json!("Hello, Ada!"),
        "nothing was saved"
    );

    let mut anonymous = visitor(&app).await;
    assert_redirect(
        &anonymous.inertia_get("/plugins/hello/").await,
        302,
        "/login",
    );
    let mut plain = login(&app, "plain").await;
    assert_eq!(
        plain.inertia_get("/plugins/hello/").await.status,
        StatusCode::FORBIDDEN
    );
    ctx.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "visitor",
            "plugin.hello.view",
        )
        .await
        .expect("grant");
    page(&mut plain, "/plugins/hello/", "Admin/Plugins/Page").await;
    assert_eq!(
        plain.inertia_get("/plugins/hello/nope").await.status,
        StatusCode::NOT_FOUND
    );

    // Disable: the hook and the page are gone, grants are kept.
    let response = client
        .inertia_json(Method::POST, "/admin/plugins/hello/disable", &json!({}))
        .await;
    assert_redirect(&response, 302, "/admin/plugins/hello");
    let home = page(&mut client, "/admin", "Admin/Dashboard").await;
    assert!(home.props.get("hello").is_none());
    assert_eq!(
        client.inertia_get("/plugins/hello/").await.status,
        StatusCode::NOT_FOUND
    );
    let listed = common::plugins(&mut client).await;
    assert_eq!(plugin(&listed)["status"], json!("disabled"));

    // Uninstall: plugin, its data and its grants are gone.
    let request =
        corlith_http::testing::inertia(Method::DELETE, "/admin/plugins/hello", client.version())
            .body(Body::empty())
            .expect("request");
    let response = client.send(request).await;
    assert_redirect(&response, 303, referer);
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Uninstalled hello."]
    );
    let listed = common::plugins(&mut client).await;
    assert_eq!(listed.props["plugins"], json!([]));
    assert!(
        ctx.kv
            .namespace(name("plugin_hello"))
            .keys("")
            .await
            .expect("kv")
            .is_empty()
    );
    assert!(
        !ctx.roles
            .permissions_of("visitor")
            .await
            .expect("perms")
            .iter()
            .any(|p| p.starts_with("plugin.hello."))
    );
    let request =
        corlith_http::testing::inertia(Method::DELETE, "/admin/plugins/hello", client.version())
            .body(Body::empty())
            .expect("request");
    assert_eq!(client.send(request).await.status, StatusCode::NOT_FOUND);
}

#[corlith_db::test]
async fn unsigned_and_malformed_packages_are_refused(db: Db) {
    let (app, _key) = trusted_app(db).await;
    admin(app.context()).await;
    let mut client = login(&app, "root").await;
    let referer = "/admin/plugins";

    let response = upload(&mut client, &hello_package(None)).await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert!(
        errors["package"]
            .as_str()
            .expect("message")
            .contains("not signed"),
        "{errors}"
    );

    let (stranger, _) = generate_keypair();
    let response = upload(&mut client, &hello_package(Some(&stranger))).await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert!(
        errors["package"]
            .as_str()
            .expect("message")
            .contains("not trusted for this plugin id"),
        "{errors}"
    );

    let response = upload(&mut client, b"not a package").await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert!(errors["package"].is_string(), "{errors}");

    // No `package` field at all.
    let request = corlith_http::testing::inertia(Method::POST, "/admin/plugins", client.version())
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header("referer", "http://localhost:8080/admin/plugins")
        .body(Body::from(format!("--{BOUNDARY}--\r\n")))
        .expect("request");
    let response = client.send(request).await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(
        errors,
        json!({ "package": "choose a plugin package to upload" })
    );
    // Not multipart.
    let response = send(
        &mut client,
        Method::POST,
        "/admin/plugins",
        json!({}),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert!(errors["package"].is_string());

    let listed = common::plugins(&mut client).await;
    assert_eq!(listed.props["plugins"], json!([]));
}

/// A package that names its pages is linked to those and to its first one; what it does not name
/// (a download, say) stays in the review, not among the links.
#[corlith_db::test]
async fn pages_are_linked_by_their_names(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|s| s.plugins.allow_unsigned = true)
    })
    .await;
    admin(app.context()).await;
    let mut client = login(&app, "root").await;
    let route = |path: &str, title: &str| {
        format!(
            "\n[[routes]]\nmethod = \"GET\"\npath = \"{path}\"\npermission = \"plugin.hello.view\"\n{title}"
        )
    };
    let extra = route("greetings/new", "title = \"New greeting\"\n") + &route("export/all", "");
    let response = upload(&mut client, &hello_package_with(None, &extra)).await;
    assert_redirect(&response, 302, "/admin/plugins/hello");
    let listed = common::plugins(&mut client).await;
    let info = plugin(&listed);
    assert_eq!(
        info["routes"],
        json!([
            { "path": "/plugins/hello/", "label": "Hello" },
            { "path": "/plugins/hello/greetings/new", "label": "New greeting" }
        ])
    );
    let declared = info["declared_routes"].as_array().expect("routes");
    assert!(
        declared
            .iter()
            .any(|route| route["path"] == "/plugins/hello/export/all"),
        "{declared:?}"
    );
}

#[corlith_db::test]
async fn unsigned_packages_install_when_explicitly_allowed(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|s| s.plugins.allow_unsigned = true)
    })
    .await;
    admin(app.context()).await;
    let mut client = login(&app, "root").await;
    // An extra declared route the guest answers with plain text (`Response::not_found`).
    let extra =
        "\n[[routes]]\nmethod = \"GET\"\npath = \"raw\"\npermission = \"plugin.hello.view\"\n";
    let response = upload(&mut client, &hello_package_with(None, extra)).await;
    assert_redirect(&response, 302, "/admin/plugins/hello");
    let listed = common::plugins(&mut client).await;
    assert_eq!(listed.props["allow_unsigned"], json!(true));
    assert_eq!(plugin(&listed)["trust"], json!("unsigned"));
    assert_eq!(
        plugin(&listed)["routes"],
        json!([
            { "path": "/plugins/hello/", "label": "Hello" },
            { "path": "/plugins/hello/raw", "label": "Raw" }
        ])
    );
    let body = consent(&mut client, "hello", json!(["log", "kv"])).await;
    let response = client
        .inertia_json(Method::POST, "/admin/plugins/hello/enable", &body)
        .await;
    assert_redirect(&response, 302, "/admin/plugins/hello");

    // Non-UI content is passed through with the plugin crate's hardened headers only.
    let raw = client.get("/plugins/hello/raw").await;
    assert_eq!(raw.status, StatusCode::NOT_FOUND);
    assert_eq!(raw.text(), "not found");
    assert!(
        raw.header("content-type")
            .expect("type")
            .starts_with("text/plain")
    );
    assert_eq!(
        raw.header("content-security-policy"),
        Some("default-src 'none'; sandbox")
    );
    assert!(!raw.is_inertia());
    // Unknown plugins are not found.
    for path in [
        "/admin/plugins/ghost/enable",
        "/admin/plugins/ghost/disable",
    ] {
        let response = client
            .inertia_json(
                Method::POST,
                path,
                &json!({ "capabilities": [], "password": PASSWORD }),
            )
            .await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
    }
}

/// An upload over the body limit is read and discarded, then answered with the readable
/// 413 `Error` page (not a reset connection); the form states the limit.
#[corlith_db::test]
async fn oversized_uploads_get_a_readable_413(db: Db) {
    const LIMIT: usize = 64 * 1024;
    let app = app_with(db, |builder| builder.body_limit(LIMIT)).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;
    let page = common::plugins(&mut client).await;
    assert_eq!(
        page.props["max_upload_bytes"],
        json!(LIMIT - corlith_admin::PLUGIN_MULTIPART_OVERHEAD)
    );

    let body = vec![b'x'; LIMIT * 2];
    let request = corlith_http::testing::inertia(Method::POST, "/admin/plugins", client.version())
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header("content-length", body.len().to_string())
        .header("referer", "http://localhost:8080/admin/plugins")
        .body(Body::from(body))
        .expect("request");
    let response = client.send(request).await;
    assert_eq!(response.status, StatusCode::PAYLOAD_TOO_LARGE);
    let error = assert_inertia_component(&response, "Error");
    assert_eq!(error.props["status"], json!(413));
    assert!(
        error.props["message"]
            .as_str()
            .is_some_and(|m| m.contains("(64 KB)")),
        "{}",
        error.props["message"]
    );
    assert!(
        error.props["auth"]["user"].is_object(),
        "a normal page: shared props"
    );
    assert!(ctx.plugins.list().await.expect("list").is_empty());

    // Far beyond the limit the body is not read at all; the connection is closed.
    let request = corlith_http::testing::inertia(Method::PUT, "/admin/config", client.version())
        .header("content-type", "application/json")
        .header("content-length", (LIMIT * 100).to_string())
        .body(Body::from("{}"))
        .expect("request");
    let response = client.send(request).await;
    assert_eq!(response.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(response.header("connection"), Some("close"));

    // CSRF still applies to an oversized request.
    let request = corlith_http::testing::inertia(Method::POST, "/admin/plugins", client.version())
        .header("content-length", (LIMIT + 1).to_string())
        .body(Body::from(vec![0u8; LIMIT + 1]))
        .expect("request");
    let response = client.send_without_xsrf(request).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);

    // Within the limit nothing changes.
    let request = corlith_http::testing::inertia(Method::PUT, "/admin/config", client.version())
        .header("content-type", "application/json")
        .header("referer", "http://localhost:8080/admin/config")
        .body(Body::from(
            json!({ "name": "Small", "front_page_subtype": "" }).to_string(),
        ))
        .expect("request");
    assert_redirect(&client.send(request).await, 303, "/admin/config");
}

/// `minimal`-style manifest: `id` running the `hello` component on `page.props`.
fn minimal_manifest(id: &str, version: &str, dependencies: &str) -> String {
    format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"{version}\"\napi_version = \"0.3\"\n\
         capabilities = [\"log\", \"kv\"]\n{dependencies}\n[[hooks]]\nname = \"page.props\"\n"
    )
}

fn package_from(manifest: &str, wasm: Vec<u8>, key: &SigningKey) -> Vec<u8> {
    let mut package = Package::new(manifest.as_bytes().to_vec(), wasm).expect("valid package");
    package.sign(key);
    package.to_archive().expect("archive")
}

/// The `hello` manifest at `version`, requesting `capabilities`.
fn hello_at(version: &str, capabilities: &str) -> String {
    let manifest =
        std::fs::read_to_string(examples_dir().join("hello/plugin.toml")).expect("manifest");
    manifest
        .replace("version = \"0.1.0\"", &format!("version = \"{version}\""))
        .replace(
            "capabilities = [\"log\", \"kv\"]",
            &format!("capabilities = [{capabilities}]"),
        )
}

async fn post(client: &mut TestClient, path: &str, body: Value) -> TestResponse {
    send(client, Method::POST, path, body, "/admin/plugins").await
}

fn find<'a>(page: &'a corlith_http::inertia::Page, id: &str) -> &'a Value {
    page.props["plugins"]
        .as_array()
        .expect("plugins")
        .iter()
        .find(|plugin| plugin["id"] == json!(id))
        .unwrap_or_else(|| panic!("plugin {id} listed"))
}

fn listed_versions(plugin: &Value) -> Vec<(String, bool, bool)> {
    plugin["versions"]
        .as_array()
        .expect("versions")
        .iter()
        .map(|v| {
            (
                v["version"].as_str().expect("version").to_owned(),
                v["current"] == json!(true),
                v["previous"] == json!(true),
            )
        })
        .collect()
}

#[corlith_db::test]
async fn versions_rollback_and_activation_with_review(db: Db) {
    let (app, key) = trusted_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;
    let upload_version = |version: &str, capabilities: &str| {
        package_from(&hello_at(version, capabilities), hello_wasm(), &key)
    };

    let response = upload(&mut client, &upload_version("0.1.0", "\"log\", \"kv\"")).await;
    assert_redirect(&response, 302, "/admin/plugins/hello");
    let body = consent(&mut client, "hello", json!(["log", "kv"])).await;
    let response = post(&mut client, "/admin/plugins/hello/enable", body).await;
    assert_redirect(&response, 302, "/admin/plugins/hello");

    // Nothing to roll back to yet: explained on the page, not an error page.
    let response = post(&mut client, "/admin/plugins/hello/rollback", json!({})).await;
    let errors = errors_after(&mut client, &response, "/admin/plugins").await;
    assert!(
        errors["plugin"]
            .as_str()
            .expect("message")
            .contains("no previous version"),
        "{errors}"
    );

    // 0.2.0 asks for more: it is staged for review beside 0.1.0, which keeps running.
    let wider = "\"log\", \"kv\", \"config:read\"";
    let response = upload(&mut client, &upload_version("0.2.0", wider)).await;
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Hello 0.2.0 needs review before it replaces the running version: review the update."]
    );
    let listed = common::plugins(&mut client).await;
    let hello = find(&listed, "hello");
    assert_eq!(hello["version"], json!("0.1.0"));
    assert_eq!(hello["status"], json!("enabled"));
    assert_eq!(hello["active"], json!(true));
    let candidate = &hello["candidate"];
    assert_eq!(candidate["version"], json!("0.2.0"));
    assert_eq!(candidate["trust"], json!("trusted"));
    assert!(
        !candidate["reasons"].as_array().expect("reasons").is_empty(),
        "{candidate}"
    );
    assert_eq!(candidate["consent_sha256"].as_str().map(str::len), Some(64));
    assert_ne!(candidate["consent_sha256"], hello["consent_sha256"]);
    let config_read = candidate["capabilities"]
        .as_array()
        .expect("capabilities")
        .iter()
        .find(|capability| capability["id"] == json!("config:read"))
        .cloned()
        .expect("the new capability is on the candidate's consent screen");
    assert_eq!(config_read["granted"], json!(false));
    // The running version still serves its hooks.
    let home = page(&mut client, "/admin", "Admin/Dashboard").await;
    assert_eq!(home.props["hello"], json!("Hello, world!"));
    // Approval is bound to the candidate's consent digest, and to plugin administrators.
    let mut wrong = approval(&mut client, "hello", json!(["log", "kv", "config:read"])).await;
    wrong["consent_sha256"] = json!("0".repeat(64));
    let response = post(&mut client, "/admin/plugins/hello/approve", wrong).await;
    let errors = errors_after(&mut client, &response, "/admin/plugins").await;
    assert!(errors["plugin"].is_string(), "{errors}");
    role(ctx, "viewer", &["admin.access"]).await;
    user(ctx, "vera", &["viewer"]).await;
    let mut viewer = login(&app, "vera").await;
    for path in [
        "/admin/plugins/hello/approve",
        "/admin/plugins/hello/reject",
    ] {
        let response = post(&mut viewer, path, json!({})).await;
        assert_eq!(response.status, StatusCode::FORBIDDEN, "{path}");
    }
    let body = approval(&mut client, "hello", json!(["log", "kv", "config:read"])).await;
    let response = post(&mut client, "/admin/plugins/hello/approve", body).await;
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Hello 0.2.0 is now active."]
    );
    let listed = common::plugins(&mut client).await;
    let hello = find(&listed, "hello");
    assert_eq!(hello["version"], json!("0.2.0"));
    assert_eq!(hello["status"], json!("enabled"));
    assert_eq!(hello["candidate"], Value::Null);
    assert_eq!(
        listed_versions(hello),
        [
            ("0.1.0".to_owned(), false, true),
            ("0.2.0".to_owned(), true, false)
        ]
    );
    // 0.3.0 asks for less again and keeps running.
    upload(&mut client, &upload_version("0.3.0", "\"log\", \"kv\"")).await;
    let listed = common::plugins(&mut client).await;
    let hello = find(&listed, "hello");
    assert_eq!(hello["version"], json!("0.3.0"));
    assert_eq!(hello["status"], json!("enabled"));
    assert_eq!(hello["active"], json!(true));
    assert_eq!(
        hello["versions"][1],
        json!({ "version": "0.2.0", "current": false, "previous": true, "trust": "trusted",
                "granted": ["log", "kv", "config:read"], "removes": [] })
    );

    // Activating 0.2.0 again would restore a grant the site no longer gives: it is staged
    // for review beside 0.3.0, which keeps running until the administrator approves it.
    let response = post(
        &mut client,
        "/admin/plugins/hello/activate",
        json!({ "version": "0.2.0" }),
    )
    .await;
    assert_redirect(&response, 302, "/admin/plugins/hello");
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Hello 0.2.0 needs review before it replaces the running version: review the update."]
    );
    let listed = common::plugins(&mut client).await;
    let hello = find(&listed, "hello");
    assert_eq!(hello["version"], json!("0.3.0"));
    assert_eq!(hello["status"], json!("enabled"));
    assert_eq!(hello["active"], json!(true));
    assert_eq!(hello["candidate"]["version"], json!("0.2.0"));
    let body = approval(&mut client, "hello", json!(["log", "kv", "config:read"])).await;
    let response = post(&mut client, "/admin/plugins/hello/approve", body).await;
    assert_redirect(&response, 302, "/admin/plugins/hello");
    let listed = common::plugins(&mut client).await;
    assert_eq!(find(&listed, "hello")["version"], json!("0.2.0"));
    let home = page(&mut client, "/admin", "Admin/Dashboard").await;
    assert_eq!(home.props["hello"], json!("Hello, world!"));

    // Rollback returns to 0.3.0, whose grant is a subset: it runs at once.
    let response = post(&mut client, "/admin/plugins/hello/rollback", json!({})).await;
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Hello 0.3.0 is now active."]
    );
    let listed = common::plugins(&mut client).await;
    assert_eq!(find(&listed, "hello")["status"], json!("enabled"));

    // Unknown or malformed versions are field errors.
    for (version, needle) in [("9.9.9", "0.1.0, 0.2.0, 0.3.0"), ("nine", "not a version")] {
        let response = post(
            &mut client,
            "/admin/plugins/hello/activate",
            json!({ "version": version }),
        )
        .await;
        let errors = errors_after(&mut client, &response, "/admin/plugins").await;
        assert!(
            errors["version"]
                .as_str()
                .expect("message")
                .contains(needle),
            "{errors}"
        );
    }

    // The compile cache is in use: verified artifacts are kept beside the packages.
    let cache = ctx.settings.plugins.dir.join(".cache").join("artifacts");
    assert!(
        std::fs::read_dir(&cache)
            .expect("cache dir")
            .next()
            .is_some(),
        "compiled code cached in {}",
        cache.display()
    );

    // Only plugin administrators may switch versions.
    role(ctx, "editor", &["admin.access"]).await;
    user(ctx, "eddie", &["editor"]).await;
    let mut editor = login(&app, "eddie").await;
    for path in [
        "/admin/plugins/hello/rollback",
        "/admin/plugins/hello/activate",
    ] {
        let response = post(&mut editor, path, json!({ "version": "0.1.0" })).await;
        assert_eq!(response.status, StatusCode::FORBIDDEN, "{path}");
    }
    let listed = common::plugins(&mut client).await;
    assert_eq!(find(&listed, "hello")["version"], json!("0.3.0"));
}

/// A version signed by another trusted key (without a rotation statement from the pinned
/// one) is staged for review with the publisher change shown; discarding it leaves the
/// running version as it was.
#[corlith_db::test]
async fn a_staged_update_can_be_discarded_and_the_running_version_is_untouched(db: Db) {
    let (first, first_public) = generate_keypair();
    let (second, second_public) = generate_keypair();
    let app = app_with(db, move |builder| {
        builder.settings(|s| s.plugins.trusted_keys = vec![first_public, second_public])
    })
    .await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;
    let capabilities = "\"log\", \"kv\"";
    let response = upload(
        &mut client,
        &package_from(&hello_at("0.1.0", capabilities), hello_wasm(), &first),
    )
    .await;
    assert_redirect(&response, 302, "/admin/plugins/hello");
    let body = consent(&mut client, "hello", json!(["log", "kv"])).await;
    let response = post(&mut client, "/admin/plugins/hello/enable", body).await;
    assert_redirect(&response, 302, "/admin/plugins/hello");

    // Nothing staged yet: discarding is explained on the page.
    let response = post(&mut client, "/admin/plugins/hello/reject", json!({})).await;
    let errors = errors_after(&mut client, &response, "/admin/plugins").await;
    assert!(errors["plugin"].is_string(), "{errors}");

    let response = upload(
        &mut client,
        &package_from(&hello_at("0.2.0", capabilities), hello_wasm(), &second),
    )
    .await;
    assert_redirect(&response, 302, "/admin/plugins/hello");
    let listed = common::plugins(&mut client).await;
    let hello = find(&listed, "hello");
    assert_eq!(hello["version"], json!("0.1.0"));
    assert_eq!(hello["status"], json!("enabled"));
    let candidate = &hello["candidate"];
    assert_eq!(candidate["version"], json!("0.2.0"));
    assert!(candidate["publisher_change"].is_object(), "{candidate}");
    assert_ne!(
        candidate["publisher_change"]["previous"],
        candidate["publisher_change"]["current"]
    );
    let home = page(&mut client, "/admin", "Admin/Dashboard").await;
    assert_eq!(home.props["hello"], json!("Hello, world!"), "still running");

    // In the list it stands on top, with the reason.
    let list = page(&mut client, "/admin/plugins", "Admin/Plugins/Index").await;
    assert_eq!(
        list.props["plugins"][0],
        json!({
            "id": "hello", "name": "Hello", "version": "0.1.0",
            "description": hello["description"], "status": "enabled", "trust": "trusted",
            "home": { "path": "/plugins/hello/", "label": "Hello" },
            "needs": [{ "kind": "update", "text": "0.2.0" }], "picture": null
        })
    );
    // What is not installed has no page.
    for none in ["/admin/plugins/nobody", "/admin/plugins/No%20body"] {
        let response = client.inertia_get(none).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{none}");
    }

    let response = post(&mut client, "/admin/plugins/hello/reject", json!({})).await;
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Discarded the update to hello."]
    );
    let listed = common::plugins(&mut client).await;
    let hello = find(&listed, "hello");
    assert_eq!(hello["candidate"], Value::Null);
    assert_eq!(hello["version"], json!("0.1.0"));
    assert_eq!(hello["status"], json!("enabled"));
    assert_eq!(listed_versions(hello), [("0.1.0".to_owned(), true, false)]);
    let home = page(&mut client, "/admin", "Admin/Dashboard").await;
    assert_eq!(home.props["hello"], json!("Hello, world!"));
}

#[corlith_db::test]
async fn dependencies_deprecations_and_local_modification(db: Db) {
    let (app, key) = trusted_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;
    upload(&mut client, &hello_package(Some(&key))).await;
    let needy = minimal_manifest("needy", "1.0.0", "dependencies = { hello = \"^0.1\" }\n");
    upload(&mut client, &package_from(&needy, hello_wasm(), &key)).await;

    // Unmet: hello is installed but off; enabling needy is refused in place.
    let listed = common::plugins(&mut client).await;
    assert_eq!(
        find(&listed, "needy")["requires"],
        json!([{ "id": "hello", "requirement": "^0.1", "installed": "0.1.0", "enabled": false, "satisfied": false }])
    );
    let body = consent(&mut client, "needy", json!(["log", "kv"])).await;
    let response = post(&mut client, "/admin/plugins/needy/enable", body).await;
    let errors = errors_after(&mut client, &response, "/admin/plugins").await;
    assert!(
        errors["plugin"]
            .as_str()
            .expect("message")
            .contains("`hello`"),
        "{errors}"
    );

    for id in ["hello", "needy"] {
        let body = consent(&mut client, id, json!(["log", "kv"])).await;
        let response = post(&mut client, &format!("/admin/plugins/{id}/enable"), body).await;
        assert_redirect(&response, 302, &format!("/admin/plugins/{id}"));
    }
    let listed = common::plugins(&mut client).await;
    assert_eq!(
        find(&listed, "needy")["requires"][0]["satisfied"],
        json!(true)
    );
    assert_eq!(find(&listed, "hello")["dependents"], json!(["needy"]));

    // Disabling or uninstalling hello is refused while needy runs; the page names it.
    for (method, path) in [
        (Method::POST, "/admin/plugins/hello/disable"),
        (Method::DELETE, "/admin/plugins/hello"),
    ] {
        let response = send(&mut client, method, path, json!({}), "/admin/plugins").await;
        let errors = errors_after(&mut client, &response, "/admin/plugins").await;
        assert!(
            errors["plugin"]
                .as_str()
                .expect("message")
                .contains("`needy`"),
            "{path}: {errors}"
        );
    }
    let listed = common::plugins(&mut client).await;
    assert_eq!(find(&listed, "hello")["status"], json!("enabled"));

    // A plugin built against the deprecated interface says so.
    let legacy = corlith_plugin::testing::example_guest("legacy").expect("legacy guest");
    let manifest =
        std::fs::read_to_string(examples_dir().join("legacy/plugin.toml")).expect("manifest");
    upload(&mut client, &package_from(&manifest, legacy, &key)).await;
    let listed = common::plugins(&mut client).await;
    let legacy = find(&listed, "legacy");
    assert_eq!(legacy["api_version"], json!("0.1"));
    let notice = legacy["deprecations"][0].as_str().expect("a notice");
    assert!(notice.contains("deprecated"), "{notice}");

    // Files changed on disk after install void the signature: shown as locally modified.
    let component = ctx
        .settings
        .plugins
        .dir
        .join("needy")
        .join("1.0.0")
        .join("plugin.wasm");
    let mut bytes = std::fs::read(&component).expect("read");
    bytes.push(0);
    std::fs::write(&component, bytes).expect("tamper");
    let listed = common::plugins(&mut client).await;
    let needy = find(&listed, "needy");
    assert_eq!(needy["trust"], json!("modified"));
    assert_eq!(needy["integrity"], json!("modified"));
    assert_eq!(needy["versions"][0]["trust"], json!("modified"));
    assert_eq!(find(&listed, "hello")["trust"], json!("trusted"));
    // The list is told so after it is shown.
    let request = corlith_http::testing::inertia(Method::GET, "/admin/plugins", client.version())
        .header("x-inertia-partial-component", "Admin/Plugins/Index")
        .header("x-inertia-partial-data", "modified")
        .body(Body::empty())
        .expect("request");
    let told = client.send(request).await.page();
    assert_eq!(told.props["modified"], json!(["needy"]));
}

#[corlith_db::test]
async fn plugin_assets_are_served_with_the_access_of_its_pages(db: Db) {
    let (app, key) = trusted_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "visitor", &["admin.access"]).await;
    user(ctx, "plain", &["visitor"]).await;
    let mut root = login(&app, "root").await;
    let manifest = std::fs::read(examples_dir().join("hello/plugin.toml")).expect("manifest");
    let mut package = Package::new(manifest, hello_wasm()).expect("package");
    package
        .insert_asset("notes.txt", b"hello notes".to_vec())
        .expect("asset");
    // Packaged, but a type browsers would run or render as style: never served.
    package
        .insert_asset("style.css", b"body { color: teal }".to_vec())
        .expect("asset");
    package.sign(&key);
    upload(&mut root, &package.to_archive().expect("archive")).await;
    let url = "/plugin-assets/hello/0.1.0/notes.txt";
    // Not served while the plugin is off.
    assert_eq!(root.get(url).await.status, StatusCode::NOT_FOUND);
    let body = consent(&mut root, "hello", json!(["log", "kv"])).await;
    post(&mut root, "/admin/plugins/hello/enable", body).await;
    role(ctx, "reader", &["plugin.hello.view"]).await;
    user(ctx, "reader", &["reader"]).await;

    let served = root.get(url).await;
    assert_eq!(served.status, StatusCode::OK, "{}", served.text());
    assert_eq!(served.text(), "hello notes");
    let header = |name: &str| {
        served
            .headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    assert!(header("content-type").is_some_and(|v| v.starts_with("text/plain")));
    assert_eq!(header("x-content-type-options").as_deref(), Some("nosniff"));
    assert_eq!(
        header("cache-control").as_deref(),
        Some("private, max-age=31536000, immutable"),
        "gated files never go to shared caches"
    );
    // Same access as the plugin's pages.
    let mut reader = login(&app, "reader").await;
    assert_eq!(reader.get(url).await.status, StatusCode::OK);
    let mut plain = login(&app, "plain").await;
    assert_eq!(plain.get(url).await.status, StatusCode::FORBIDDEN);
    let mut anonymous = visitor(&app).await;
    let response = anonymous.get(url).await;
    assert!(response.status.is_redirection(), "{}", response.status);
    // Only the active version, only files the package carries.
    for missing in [
        "/plugin-assets/hello/0.2.0/notes.txt",
        "/plugin-assets/hello/0.1.0/style.css",
        "/plugin-assets/hello/0.1.0/other.txt",
        "/plugin-assets/hello/0.1.0/../plugin.toml",
        "/plugin-assets/hello/0.1.0/plugin.wasm",
        "/plugin-assets/hello/not-a-version/notes.txt",
        "/plugin-assets/ghost/0.1.0/notes.txt",
    ] {
        assert_eq!(
            root.get(missing).await.status,
            StatusCode::NOT_FOUND,
            "{missing}"
        );
    }
}
