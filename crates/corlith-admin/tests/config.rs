//! Configuration export and import end to end: download, preview (dry run), apply with
//! the current password, and refusal of unsafe archives, stale previews and wrong
//! passwords — never a partial import.

mod common;

use std::io::Read;

use axum::body::Body;
use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_http::testing::{TestClient, TestResponse, assert_inertia_component};
use corlith_kernel::config_transfer::digest;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde_json::{Value, json};

const CONFIG: &str = "/admin/config";
const BOUNDARY: &str = "corlith-config-boundary";

/// The files of an archive, by name.
fn files(archive: &[u8]) -> Vec<(String, String)> {
    let mut tar = tar::Archive::new(GzDecoder::new(archive));
    tar.entries()
        .expect("entries")
        .map(|entry| {
            let mut entry = entry.expect("entry");
            let name = entry.path().expect("path").to_string_lossy().into_owned();
            let mut text = String::new();
            entry.read_to_string(&mut text).expect("text");
            (name, text)
        })
        .collect()
}

fn archive(files: &[(&str, &str)]) -> Vec<u8> {
    let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (name, text) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(text.len() as u64);
        header.set_mode(0o644);
        // Raw name bytes: `set_path` would refuse the hostile ones this test needs.
        let raw = &mut header.as_gnu_mut().expect("gnu").name;
        raw[..name.len()].copy_from_slice(name.as_bytes());
        header.set_cksum();
        builder.append(&header, text.as_bytes()).expect("append");
    }
    builder.into_inner().expect("tar").finish().expect("gzip")
}

async fn post(
    client: &mut TestClient,
    path: &str,
    archive: &[u8],
    fields: &[(&str, &str)],
) -> TestResponse {
    let mut body = Vec::new();
    for (name, value) in fields {
        body.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"archive\"; filename=\"c.tar.gz\"\r\n\
             Content-Type: application/gzip\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(archive);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    let request = corlith_http::testing::inertia(Method::POST, path, client.version())
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header("referer", "http://localhost:8080/admin/config")
        .body(Body::from(body))
        .expect("request");
    client.send(request).await
}

async fn export(client: &mut TestClient) -> Vec<u8> {
    let response = client.get("/admin/config/export").await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    assert_eq!(response.header("content-type"), Some("application/gzip"));
    assert_eq!(
        response.header("content-disposition"),
        Some("attachment; filename=\"configuration.tar.gz\"")
    );
    response.body.to_vec()
}

#[corlith_db::test]
async fn export_preview_and_apply(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;

    let page = page(&mut client, CONFIG, "Admin/Config/Index").await;
    assert_props(
        &page,
        &[
            "site_settings",
            "images",
            "home_item",
            "home_listings",
            "time_zone",
            "export_available",
            "import_preview",
            "max_archive_bytes",
        ],
    );
    assert_eq!(page.props["export_available"], json!(true));
    assert_eq!(page.props["import_preview"], Value::Null);
    assert_eq!(page.props["max_archive_bytes"], json!(4 * 1024 * 1024));

    // The export holds the portable documents, never the module install markers.
    let exported = export(&mut client).await;
    let names: Vec<String> = files(&exported).into_iter().map(|(name, _)| name).collect();
    assert!(
        names.contains(&"subtype.content.article.yml".to_owned()),
        "{names:?}"
    );
    assert!(
        names.iter().all(|name| !name.starts_with("system.module.")),
        "{names:?}"
    );

    // Change the site name in a copy of the export and drop the `page` subtype
    // with how it is shown.
    let mut changed: Vec<(String, String)> = files(&exported)
        .into_iter()
        .filter(|(name, _)| !name.contains(".content.page."))
        .collect();
    changed.push((
        "system.site.yml".to_owned(),
        "name: Imported\nfront_page_subtype: ''\n".to_owned(),
    ));
    let borrowed: Vec<(&str, &str)> = changed
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let upload = archive(&borrowed);

    // Thirty-eighth review AE5: a preview compares the archive with what is stored, so the gate
    // asks it for the password given in the request as it asks the import; without it, or with
    // a wrong one, nothing is reported.
    for fields in [&[][..], &[("password", "not the password")][..]] {
        let response = post(&mut client, "/admin/config/import/preview", &upload, fields).await;
        let errors = errors_after(&mut client, &response, CONFIG).await;
        assert!(errors["password"].is_string(), "{fields:?}: {errors}");
    }
    let response = post(
        &mut client,
        "/admin/config/import/preview",
        &upload,
        &[("password", PASSWORD)],
    )
    .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let preview =
        assert_inertia_component(&response, "Admin/Config/Index").props["import_preview"].clone();
    assert_eq!(
        preview,
        json!({
            "digest": digest(&upload),
            "created": ["system.site"],
            "updated": [],
            "deleted": ["presentation.content.page.full", "subtype.content.page"],
            "warnings": [],
        })
    );
    assert!(
        ctx.config.get("system.site").await.expect("get").is_none(),
        "nothing changed"
    );

    // Applying needs the previewed digest and the current password.
    let response = post(
        &mut client,
        "/admin/config/import",
        &upload,
        &[("digest", &digest(&upload))],
    )
    .await;
    let errors = errors_after(&mut client, &response, CONFIG).await;
    assert!(errors["password"].is_string(), "{errors}");
    let response = post(
        &mut client,
        "/admin/config/import",
        &upload,
        &[
            ("digest", &digest(&upload)),
            ("password", "not my password at all"),
        ],
    )
    .await;
    let errors = errors_after(&mut client, &response, CONFIG).await;
    assert_eq!(
        errors["password"],
        json!(corlith_admin::config_wrong_password())
    );
    let response = post(
        &mut client,
        "/admin/config/import",
        &upload,
        &[("digest", &"0".repeat(64)), ("password", PASSWORD)],
    )
    .await;
    let errors = errors_after(&mut client, &response, CONFIG).await;
    assert!(
        errors["archive"]
            .as_str()
            .is_some_and(|m| m.contains("previewed")),
        "{errors}"
    );
    let response = post(
        &mut client,
        "/admin/config/import",
        &upload,
        &[("password", PASSWORD)],
    )
    .await;
    let errors = errors_after(&mut client, &response, CONFIG).await;
    assert!(
        errors["archive"]
            .as_str()
            .is_some_and(|m| m.contains("Preview")),
        "{errors}"
    );
    assert!(ctx.config.get("system.site").await.expect("get").is_none());

    let response = post(
        &mut client,
        "/admin/config/import",
        &upload,
        &[("digest", &digest(&upload)), ("password", PASSWORD)],
    )
    .await;
    assert_redirect(&response, 302, CONFIG);
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Configuration imported: 1 created, 0 updated, 2 deleted."]
    );
    assert_eq!(ctx.site().await.expect("site").name, "Imported");
    assert!(
        !ctx.permissions.contains("content.page.create"),
        "subtype permissions follow"
    );
    // Module markers were kept: nothing is reinstalled.
    assert!(
        ctx.config
            .get("system.module.admin")
            .await
            .expect("get")
            .is_some()
    );

    // The same archive again changes nothing.
    let response = post(
        &mut client,
        "/admin/config/import",
        &upload,
        &[("digest", &digest(&upload)), ("password", PASSWORD)],
    )
    .await;
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Nothing to import: the configuration already matches."]
    );
}

#[corlith_db::test]
async fn unsafe_or_invalid_archives_change_nothing(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;
    let before = ctx.config.list("").await.expect("list");

    for (upload, expected) in [
        (archive(&[("../escape.yml", "a: 1\n")]), "unsafe entry path"),
        (
            archive(&[("system.module.admin.yml", "version: x\n")]),
            "cannot be imported",
        ),
        (
            archive(&[("system.site.yml", "name: [unclosed\n")]),
            "system.site",
        ),
        (b"plain bytes".to_vec(), "archive"),
        (Vec::new(), "choose"),
    ] {
        let response = post(
            &mut client,
            "/admin/config/import/preview",
            &upload,
            &[("password", PASSWORD)],
        )
        .await;
        let errors = errors_after(&mut client, &response, CONFIG).await;
        assert!(
            errors["archive"]
                .as_str()
                .is_some_and(|m| m.contains(expected)),
            "{expected}: {errors}"
        );
        let response = post(
            &mut client,
            "/admin/config/import",
            &upload,
            &[("digest", &digest(&upload)), ("password", PASSWORD)],
        )
        .await;
        let errors = errors_after(&mut client, &response, CONFIG).await;
        assert!(errors["archive"].is_string(), "{errors}");
    }
    assert_eq!(
        ctx.config.list("").await.expect("list"),
        before,
        "never a partial import"
    );
    let response = client
        .send(
            corlith_http::testing::inertia(
                Method::POST,
                "/admin/config/import/preview",
                client.version(),
            )
            .header("content-type", "text/plain")
            .header("referer", "http://localhost:8080/admin/config")
            .body(Body::from("x"))
            .expect("request"),
        )
        .await;
    let errors = errors_after(&mut client, &response, CONFIG).await;
    assert!(errors["archive"].is_string(), "{errors}");
}

#[corlith_db::test]
async fn only_configuration_administrators_export_or_import(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "editor", &["admin.access"]).await;
    user(ctx, "editor", &["editor"]).await;
    let mut client = login(&app, "editor").await;
    assert_eq!(
        client.get("/admin/config/export").await.status,
        StatusCode::FORBIDDEN
    );
    let upload = archive(&[("system.site.yml", "name: X\n")]);
    for path in ["/admin/config/import/preview", "/admin/config/import"] {
        let response = post(&mut client, path, &upload, &[("password", PASSWORD)]).await;
        assert_eq!(response.status, StatusCode::FORBIDDEN, "{path}");
    }
    let mut anonymous = visitor(&app).await;
    assert_redirect(
        &anonymous.inertia_get("/admin/config/export").await,
        302,
        "/login",
    );
}

#[corlith_db::test]
async fn step_up_has_its_own_budget_separate_from_the_login_throttle(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;
    let upload = export(&mut client).await;

    // An anonymous visitor locks the administrator's *login* by failing it...
    let mut attacker = visitor(&app).await;
    for _ in 0..10 {
        attacker
            .inertia_json(
                Method::POST,
                "/login",
                &json!({ "identifier": "root", "password": "wrong password!!" }),
            )
            .await;
    }
    // ...which does not stop the signed-in administrator's step-up.
    let response = post(
        &mut client,
        "/admin/config/import",
        &upload,
        &[("digest", &digest(&upload)), ("password", PASSWORD)],
    )
    .await;
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Nothing to import: the configuration already matches."],
        "the step-up succeeded and the import ran"
    );

    // Step-up failures have a limit of their own; once reached even the right password
    // waits, with the lockout message.
    for _ in 0..corlith_kernel::step_up::MAX_FAILURES {
        let response = post(
            &mut client,
            "/admin/config/import",
            &upload,
            &[
                ("digest", &digest(&upload)),
                ("password", "not my password"),
            ],
        )
        .await;
        let errors = errors_after(&mut client, &response, CONFIG).await;
        assert_eq!(
            errors["password"],
            json!(corlith_admin::config_wrong_password())
        );
    }
    let response = post(
        &mut client,
        "/admin/config/import",
        &upload,
        &[("digest", &digest(&upload)), ("password", PASSWORD)],
    )
    .await;
    let errors = errors_after(&mut client, &response, CONFIG).await;
    assert!(
        errors["password"]
            .as_str()
            .is_some_and(|message| message.starts_with("Too many attempts")),
        "{errors}"
    );
}

/// Apply `upload` as the signed-in user: preview, then apply with the previewed digest
/// and the password. Returns the apply response (or the refused preview's).
async fn import_archive(client: &mut TestClient, upload: &[u8]) -> TestResponse {
    let preview = post(
        client,
        "/admin/config/import/preview",
        upload,
        &[("password", PASSWORD)],
    )
    .await;
    if preview.status != StatusCode::OK {
        return preview;
    }
    post(
        client,
        "/admin/config/import",
        upload,
        &[("digest", &digest(upload)), ("password", PASSWORD)],
    )
    .await
}

/// Second review N5: `config.administer` reaches only the site settings. Content
/// structure and plugin settings in an archive need their owners' permissions (403, and
/// nothing changes), and an export leaves out what the user cannot administer.
#[corlith_db::test]
async fn n5_configuration_administrators_reach_only_their_namespace(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "configurer", &["admin.access", "config.administer"]).await;
    user(ctx, "configurer", &["configurer"]).await;
    ctx.config
        .set(
            "plugin.hello.webhook",
            &json!("https://hooks.example.com/token-123"),
        )
        .await
        .expect("a plugin setting");
    let article = ctx
        .config
        .get("subtype.content.article")
        .await
        .expect("get")
        .expect("the article subtype");
    let mut client = login(&app, "configurer").await;

    // Export: the site settings only — no subtypes, no plugin settings or their tokens.
    ctx.save_site(corlith_kernel::SiteConfig {
        slogan: String::new(),
        name: "Mine".into(),
        front_page_subtype: String::new(),
        visitor_account_links: true,
        icon: None,
        home_page: String::new(),
    })
    .await
    .expect("site");
    let exported = files(&export(&mut client).await);
    let names: Vec<&str> = exported.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["system.site.yml"], "{exported:?}");
    assert!(!exported.iter().any(|(_, text)| text.contains("token-123")));

    // Import: dropping a field of a subtype, or changing a plugin's webhook, is refused.
    let mut dropped = article.clone();
    dropped["fields"] = json!([]);
    for upload in [
        archive(&[(
            "subtype.content.article.yml",
            // JSON is YAML.
            &serde_json::to_string(&dropped).expect("json"),
        )]),
        archive(&[("plugin.hello.webhook.yml", "https://attacker.example/\n")]),
    ] {
        let response = import_archive(&mut client, &upload).await;
        assert_eq!(
            response.status,
            StatusCode::FORBIDDEN,
            "{}",
            response.text()
        );
    }
    assert_eq!(
        ctx.config
            .get("subtype.content.article")
            .await
            .expect("get"),
        Some(article),
        "the field survives"
    );
    assert_eq!(
        ctx.config.get("plugin.hello.webhook").await.expect("get"),
        Some(json!("https://hooks.example.com/token-123"))
    );

    // Its own namespace imports, and leaves every other namespace alone.
    let response = import_archive(
        &mut client,
        &archive(&[("system.site.yml", "name: Renamed\nfront_page_subtype: ''\n")]),
    )
    .await;
    assert_redirect(&response, 302, CONFIG);
    assert_eq!(ctx.site().await.expect("site").name, "Renamed");
    assert!(
        ctx.config
            .get("subtype.content.page")
            .await
            .expect("get")
            .is_some()
    );
    assert!(
        ctx.config
            .get("plugin.hello.webhook")
            .await
            .expect("get")
            .is_some()
    );
    // The import is audited, as the user, from an import.
    let log = corlith_kernel::governance::audit_log(
        ctx,
        &corlith_kernel::governance::AuditQuery {
            action: Some("config.import".into()),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .expect("log");
    assert_eq!(log.entries.len(), 1);
    assert_eq!(log.entries[0].actor_name, "configurer");
    assert_eq!(log.entries[0].source, "import");
}

/// Second review L7 and the schema rule: every imported document must match a registered
/// schema — malformed site settings and unknown documents are refused, never stored.
#[corlith_db::test]
async fn l7_imported_documents_must_match_a_registered_schema(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;
    for upload in [
        archive(&[("system.site.yml", "name: [1]\n")]),
        archive(&[("system.site.yml", "name: Fine\nextra: true\n")]),
        archive(&[("system.site.yml", "name: ''\n")]),
        archive(&[("something.else.yml", "a: 1\n")]),
        archive(&[("plugin.missing.key.yml", "1\n")]),
    ] {
        let response = post(
            &mut client,
            "/admin/config/import/preview",
            &upload,
            &[("password", PASSWORD)],
        )
        .await;
        let errors = errors_after(&mut client, &response, CONFIG).await;
        assert!(errors["archive"].is_string(), "{errors}");
    }
    assert!(ctx.config.get("system.site").await.expect("get").is_none());
    assert!(
        ctx.config
            .get("something.else")
            .await
            .expect("get")
            .is_none()
    );
    // Every page still renders.
    page(&mut client, "/admin", "Admin/Dashboard").await;
    // A malformed document that is already stored (written before the rule existed, or by
    // hand) never takes the site down: the defaults are used, public pages included.
    ctx.config
        .set("system.site", &json!({ "name": [1] }))
        .await
        .expect("a fixture write");
    let dashboard = page(&mut client, "/admin", "Admin/Dashboard").await;
    assert_eq!(
        dashboard.props["site"]["name"],
        json!(ctx.settings.app.name)
    );
    page(&mut visitor(&app).await, "/", "Site/Home").await;
}

/// Secrets: a document marked secret leaves the server as `REDACTED` (export and admin
/// page alike), and `REDACTED` sent back keeps the stored value.
#[corlith_db::test]
async fn secrets_are_redacted_and_kept(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    ctx.config.mark_secret("plugin.hello.token");
    ctx.config
        .set("plugin.hello.token", &json!("s3cr3t-token"))
        .await
        .expect("secret");
    let mut client = login(&app, "root").await;
    let exported = files(&export(&mut client).await);
    let token = exported
        .iter()
        .find(|(name, _)| name == "plugin.hello.token.yml")
        .map(|(_, text)| text.clone())
        .expect("exported, redacted");
    assert!(!token.contains("s3cr3t"), "{token}");
    assert!(token.contains(corlith_entity::REDACTED), "{token}");
    assert_eq!(
        ctx.config.get("plugin.hello.token").await.expect("get"),
        Some(json!("s3cr3t-token"))
    );
}
