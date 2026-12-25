//! Themes end to end: theme packages through the plugin lifecycle, the site's theme, the
//! `theme` shared prop and the stylesheets of full page loads, the theme file routes,
//! per-session previews, settings, and the attacks a theme author could try.

mod common;

use axum::body::Body;
use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::App;
use corlith_plugin::{Package, generate_keypair};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};

const BOUNDARY: &str = "corlith-theme-boundary";

fn harbour_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes/harbour")
}

/// The default theme's package, its manifest changed by `edit` and `assets` added.
fn harbour(
    key: &SigningKey,
    edit: impl FnOnce(String) -> String,
    assets: &[(&str, &[u8])],
) -> Vec<u8> {
    let source = Package::from_dir(&harbour_dir()).expect("the default theme reads");
    let manifest = edit(String::from_utf8(source.manifest_bytes().to_vec()).expect("utf-8"));
    let mut package = Package::new(manifest.into_bytes(), Vec::new()).expect("valid theme");
    for (path, bytes) in source.assets() {
        package.insert_asset(path, bytes.clone()).expect("asset");
    }
    for (path, bytes) in assets {
        package.insert_asset(path, bytes.to_vec()).expect("asset");
    }
    package.sign(key);
    package.to_archive().expect("archive")
}

fn version(manifest: String, version: &str) -> String {
    manifest.replace("version = \"1.0.0\"", &format!("version = \"{version}\""))
}

async fn trusted_app(db: Db) -> (App, SigningKey) {
    let (key, public) = generate_keypair();
    let app = app_with(db, move |builder| {
        builder.settings(|s| s.plugins.trusted_keys = vec![public])
    })
    .await;
    (app, key)
}

fn multipart(name: &str, filename: &str, bytes: &[u8]) -> Vec<u8> {
    let mut body = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\n\
         Content-Type: application/octet-stream\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    body
}

async fn upload(client: &mut TestClient, package: &[u8]) -> TestResponse {
    let request = corlith_http::testing::inertia(Method::POST, "/admin/plugins", client.version())
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header("referer", "http://localhost:8080/admin/themes")
        .body(Body::from(multipart("package", "theme.tar.gz", package)))
        .expect("request");
    client.send(request).await
}

/// The themes page's row of `id`.
async fn row(client: &mut TestClient, id: &str) -> Value {
    let listed = page(client, "/admin/themes", "Admin/Themes/Index").await;
    listed.props["themes"]
        .as_array()
        .expect("themes")
        .iter()
        .find(|theme| theme["package"]["id"] == json!(id))
        .cloned()
        .unwrap_or_else(|| panic!("{id} listed"))
}

/// Install (as `root`, through the admin) and enable theme `package`, then make it the
/// site's theme when `use_it`.
async fn install_enabled(client: &mut TestClient, package: &[u8], id: &str, use_it: bool) {
    let response = upload(client, package).await;
    assert_redirect(&response, 302, "/admin/themes");
    let theme = row(client, id).await;
    let response = send(
        client,
        Method::POST,
        &format!("/admin/plugins/{id}/enable"),
        json!({
            "capabilities": [],
            "consent_sha256": theme["package"]["consent_sha256"],
            "password": PASSWORD,
        }),
        "/admin/themes",
    )
    .await;
    assert_redirect(&response, 302, "/admin/themes");
    if use_it {
        let response = send(
            client,
            Method::PUT,
            "/admin/themes/site",
            json!({ "theme": id }),
            "/admin/themes",
        )
        .await;
        assert_redirect(&response, 303, "/admin/themes");
    }
}

/// The `theme` shared prop of `path` for `client`.
async fn theme_prop(client: &mut TestClient, path: &str, component: &str) -> Value {
    let page = page(client, path, component).await;
    page.props["theme"].clone()
}

/// The stylesheet links a full page load of `path` carries.
async fn linked_styles(client: &mut TestClient, path: &str) -> Vec<String> {
    let html = client.get(path).await.text();
    html.match_indices("<link rel=\"stylesheet\" href=\"")
        .map(|(at, found)| {
            let rest = &html[at + found.len()..];
            rest[..rest.find('"').expect("closing quote")].to_owned()
        })
        .collect()
}

#[corlith_db::test]
async fn a_theme_is_installed_reviewed_enabled_and_used(db: Db) {
    let (app, key) = trusted_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let mut visitor = visitor(&app).await;

    // Before any theme: the built-in look, everywhere but the admin.
    let built_in = theme_prop(&mut visitor, "/", "Site/Home").await;
    assert_eq!(built_in["id"], Value::Null);
    assert_eq!(
        built_in["zones"],
        json!([
            "announcement",
            "header",
            "navigation",
            "after_content",
            "footer"
        ])
    );
    let admin_page = page(&mut root, "/admin", "Admin/Dashboard").await;
    assert!(
        admin_page.props.get("theme").is_none(),
        "the admin has no theme"
    );

    install_enabled(&mut root, &harbour(&key, |m| m, &[]), "harbour", true).await;
    let listed = page(&mut root, "/admin/themes", "Admin/Themes/Index").await;
    assert_props(
        &listed,
        &[
            "themes",
            "site_theme",
            "previewing",
            "can_manage_packages",
            "allow_unsigned",
            "max_upload_bytes",
        ],
    );
    assert_eq!(listed.props["site_theme"], json!("harbour"));
    let theme = &listed.props["themes"][0];
    assert_eq!(theme["used"], json!(true));
    assert_eq!(theme["usable"], json!(true));
    assert_eq!(theme["package"]["capabilities"], json!([]));
    // Themes are not plugins: the plugins page does not list them.
    let plugins = common::plugins(&mut root).await;
    assert_eq!(plugins.props["plugins"], json!([]));

    // Every public page carries it; the item and term pages are arranged with a sidebar.
    let prop = theme_prop(&mut visitor, "/", "Site/Home").await;
    assert_eq!(prop["id"], json!("harbour"));
    assert_eq!(prop["preview"], json!(false));
    assert_eq!(prop["arrangements"]["item"], json!("sidebar_end"));
    assert_eq!(
        prop["classes"],
        json!(["theme-banded_header", "theme-density-comfortable"])
    );
    let sheet = prop["stylesheets"][0]
        .as_str()
        .expect("stylesheet")
        .to_owned();
    let tokens = prop["tokens"].as_str().expect("tokens").to_owned();
    assert!(
        sheet.starts_with("/theme-assets/harbour/") && sheet.ends_with("/theme.css"),
        "{sheet}"
    );
    assert!(
        tokens.starts_with("/theme-tokens/harbour/") && tokens.ends_with(".css"),
        "{tokens}"
    );
    assert_eq!(
        linked_styles(&mut visitor, "/").await,
        vec![tokens.clone(), sheet.clone()]
    );

    // The files: filtered, scoped, immutable, sandboxed, never sniffed.
    let css = visitor.get(&sheet).await;
    assert_eq!(css.status, StatusCode::OK);
    assert_eq!(css.header("content-type"), Some("text/css; charset=utf-8"));
    assert_eq!(css.header("x-content-type-options"), Some("nosniff"));
    assert_eq!(
        css.header("content-security-policy"),
        Some("default-src 'none'; sandbox")
    );
    assert_eq!(
        css.header("cache-control"),
        Some("public, max-age=31536000, immutable")
    );
    assert!(css.header("set-cookie").is_none());
    // In the cascade layer after Corlith's protections (docs/design/page-designer.md, 4.3).
    const LAYER: &str = "@layer corlith-protect,corlith-look;@layer corlith-look{";
    assert!(
        css.text().starts_with(&format!("{LAYER}.corlith-themed{{")),
        "{}",
        css.text()
    );
    let token_css = visitor.get(&tokens).await;
    assert_eq!(token_css.status, StatusCode::OK);
    assert!(
        token_css
            .text()
            .starts_with(&format!("{LAYER}.corlith-site{{--corlith-text:#1c2430;"))
    );
    for bad in [
        sheet.replace("/theme.css", "/../plugin.toml"),
        sheet.replace("/theme.css", "/LICENSE.TXT"),
        "/theme-assets/harbour/0000000000000000/theme.css".to_owned(),
        "/theme-assets/other/0000000000000000/theme.css".to_owned(),
        "/theme-tokens/harbour/0000000000000000.css".to_owned(),
    ] {
        assert_eq!(
            visitor.get(&bad).await.status,
            StatusCode::NOT_FOUND,
            "{bad}"
        );
    }

    // With a second language under `/fr`: the pages in it link the same theme files, never
    // under the language's prefix, and the files answer as before.
    let mut languages = corlith_kernel::language::LanguageSettings::default();
    languages
        .languages
        .push(corlith_kernel::language::Language {
            code: "fr".into(),
            name: "Français".into(),
            direction: corlith_kernel::language::Direction::Ltr,
            enabled: true,
            prefix: None,
            domain: None,
        });
    corlith_kernel::language::save_settings(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        languages,
    )
    .await
    .expect("languages saved");
    assert_eq!(
        linked_styles(&mut visitor, "/fr").await,
        vec![tokens.clone(), sheet.clone()]
    );
    assert_eq!(
        theme_prop(&mut visitor, "/fr", "Site/Home").await["tokens"],
        json!(tokens)
    );
    let again = visitor.get(&sheet).await;
    assert_eq!(again.status, StatusCode::OK);
    assert_eq!(again.text(), css.text());
    assert_eq!(visitor.get(&tokens).await.status, StatusCode::OK);

    // The audit log names the change.
    let audit = page(&mut root, "/admin/audit?action=theme.", "Admin/Audit/Index").await;
    let actions: Vec<&str> = audit.props["entries"]["items"]
        .as_array()
        .expect("entries")
        .iter()
        .filter_map(|entry| entry["action"].as_str())
        .collect();
    assert!(actions.contains(&"theme.activate"), "{actions:?}");

    // Back to the built-in look.
    let response = send(
        &mut root,
        Method::PUT,
        "/admin/themes/site",
        json!({ "theme": null }),
        "/admin/themes",
    )
    .await;
    assert_redirect(&response, 303, "/admin/themes");
    assert_eq!(
        theme_prop(&mut visitor, "/", "Site/Home").await["id"],
        Value::Null
    );
    assert!(linked_styles(&mut visitor, "/").await.is_empty());
}

#[corlith_db::test]
async fn credential_pages_and_the_admin_never_load_a_themes_stylesheets(db: Db) {
    let (app, key) = trusted_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    install_enabled(&mut root, &harbour(&key, |m| m, &[]), "harbour", true).await;
    let mut visitor = visitor(&app).await;
    let prop = theme_prop(&mut visitor, "/login", "Auth/Login").await;
    assert_eq!(
        prop["id"],
        json!("harbour"),
        "the layout, zones and tokens apply"
    );
    // The sign-in page links the colours-only token stylesheet (checked values only; no
    // theme font: thirteenth review D9), never the theme's own stylesheets: a theme cannot
    // hide, move or overlay the password field.
    let styles = linked_styles(&mut visitor, "/login").await;
    assert_eq!(
        styles,
        vec![
            prop["account_tokens"]
                .as_str()
                .expect("account tokens")
                .to_owned()
        ]
    );
    // The admin: neither.
    assert!(linked_styles(&mut root, "/admin").await.is_empty());
    assert!(linked_styles(&mut root, "/admin/themes").await.is_empty());
}

#[corlith_db::test]
async fn a_preview_is_seen_only_by_its_own_session(db: Db) {
    let (app, key) = trusted_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "designer", &["admin.access", "themes.administer"]).await;
    role(ctx, "editor", &["admin.access"]).await;
    user(ctx, "dee", &["designer"]).await;
    user(ctx, "eddie", &["editor"]).await;
    let mut root = login(&app, "root").await;
    // Installed and enabled, not the site's theme.
    install_enabled(&mut root, &harbour(&key, |m| m, &[]), "harbour", false).await;
    let mut visitor = visitor(&app).await;
    // Warm the anonymous page cache first.
    assert_eq!(
        theme_prop(&mut visitor, "/", "Site/Home").await["id"],
        Value::Null
    );

    let mut dee = login(&app, "dee").await;
    let response = send(
        &mut dee,
        Method::POST,
        "/admin/themes/harbour/preview",
        json!({}),
        "/admin/themes",
    )
    .await;
    assert_redirect(&response, 302, "/");
    let seen = theme_prop(&mut dee, "/", "Site/Home").await;
    assert_eq!(seen["id"], json!("harbour"));
    assert_eq!(seen["preview"], json!(true));
    assert_eq!(
        page(&mut dee, "/admin/themes", "Admin/Themes/Index")
            .await
            .props["previewing"],
        json!("harbour")
    );

    // Nobody else: not visitors (cached page or not), not another account's session.
    for _ in 0..2 {
        let prop = theme_prop(&mut visitor, "/", "Site/Home").await;
        assert_eq!(prop["id"], Value::Null);
        assert!(linked_styles(&mut visitor, "/").await.is_empty());
    }
    assert_eq!(
        theme_prop(&mut root, "/", "Site/Home").await["id"],
        Value::Null
    );
    // An account without the permission can neither start one nor see one.
    let mut eddie = login(&app, "eddie").await;
    let refused = send(
        &mut eddie,
        Method::POST,
        "/admin/themes/harbour/preview",
        json!({}),
        "/admin/themes",
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(
        theme_prop(&mut eddie, "/", "Site/Home").await["id"],
        Value::Null
    );
    // Losing the permission ends what one sees at once.
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            "designer",
            ["admin.access"],
        )
        .await
        .expect("permissions set");
    assert_eq!(
        theme_prop(&mut dee, "/", "Site/Home").await["id"],
        Value::Null
    );
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            "designer",
            ["admin.access", "themes.administer"],
        )
        .await
        .expect("permissions set");
    let response = send(
        &mut dee,
        Method::DELETE,
        "/admin/themes/preview",
        json!({}),
        "/",
    )
    .await;
    assert_redirect(&response, 303, "/admin/themes");
    assert_eq!(
        theme_prop(&mut dee, "/", "Site/Home").await["id"],
        Value::Null
    );
}

#[corlith_db::test]
async fn hostile_theme_packages_are_refused_at_upload(db: Db) {
    let (app, key) = trusted_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "script file",
            harbour(&key, |m| m, &[("app.js", b"alert(1)")]),
        ),
        (
            "html file",
            harbour(
                &key,
                |m| m,
                &[("index.html", b"<html><script>alert(1)</script>")],
            ),
        ),
        (
            "remote stylesheet",
            harbour(
                &key,
                |m| m,
                &[("theme.css", b"@import url(https://evil.example/x.css);")],
            ),
        ),
        (
            "remote font and image",
            harbour(
                &key,
                |m| m,
                &[(
                    "theme.css",
                    b"a{background:url(https://evil.example/x.png)}",
                )],
            ),
        ),
        (
            "exfiltration selector",
            harbour(
                &key,
                |m| m,
                &[
                    (
                        "theme.css",
                        b"input[name=password][value^=a]{background:url(a.png)}",
                    ),
                    ("a.png", b"\x89PNG\r\n\x1a\n"),
                ],
            ),
        ),
        (
            "expression",
            harbour(
                &key,
                |m| m,
                &[("theme.css", b"a{width:expression(alert(1))}")],
            ),
        ),
        (
            "svg with script",
            harbour(
                &key,
                |m| m,
                &[(
                    "logo.svg",
                    b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>",
                )],
            ),
        ),
        (
            "svg with an event handler",
            harbour(
                &key,
                |m| m,
                &[(
                    "logo.svg",
                    b"<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"alert(1)\"></svg>",
                )],
            ),
        ),
        (
            "oversized stylesheet",
            harbour(
                &key,
                |m| m,
                &[(
                    "theme.css",
                    format!("a{{color:red}}{}", " ".repeat(300 * 1024)).as_bytes(),
                )],
            ),
        ),
        (
            "malformed stylesheet",
            harbour(&key, |m| m, &[("theme.css", b"a { color: red")]),
        ),
        (
            "overlay of the admin",
            harbour(
                &key,
                |m| m,
                &[("theme.css", b".corlith-admin{display:none}")],
            ),
        ),
    ];
    for (case, package) in cases {
        let response = upload(&mut root, &package).await;
        let errors = errors_after(&mut root, &response, "/admin/themes").await;
        assert!(errors["package"].is_string(), "{case}: {errors}");
        assert!(
            ctx.plugins.list().await.expect("list").is_empty(),
            "{case}: nothing installed"
        );
    }
    // A manifest asking for code or authority is no theme.
    let mut manifest = String::from_utf8(
        Package::from_dir(&harbour_dir())
            .expect("reads")
            .manifest_bytes()
            .to_vec(),
    )
    .expect("utf-8");
    manifest = manifest.replace("license = ", "capabilities = [\"kv\"]\nlicense = ");
    assert!(Package::new(manifest.into_bytes(), Vec::new()).is_err());
}

#[corlith_db::test]
async fn an_upgrade_adding_a_stylesheet_waits_for_review(db: Db) {
    let (app, key) = trusted_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    install_enabled(&mut root, &harbour(&key, |m| m, &[]), "harbour", true).await;
    let mut visitor = visitor(&app).await;
    let before = theme_prop(&mut visitor, "/", "Site/Home").await;

    let upgrade = harbour(
        &key,
        |m| {
            version(m, "1.1.0").replace(
                "stylesheets = [\"theme.css\"]",
                "stylesheets = [\"theme.css\", \"extra.css\"]",
            )
        },
        &[("extra.css", b".site-header{border-bottom-width:4px}")],
    );
    let response = upload(&mut root, &upgrade).await;
    assert_redirect(&response, 302, "/admin/themes");
    let theme = row(&mut root, "harbour").await;
    let candidate = &theme["package"]["candidate"];
    assert_eq!(candidate["version"], json!("1.1.0"));
    assert!(
        candidate["reasons"]
            .to_string()
            .contains("theme stylesheet `extra.css`"),
        "{candidate}"
    );
    // The running version keeps serving visitors until the update is approved.
    assert_eq!(theme_prop(&mut visitor, "/", "Site/Home").await, before);
    let response = send(
        &mut root,
        Method::POST,
        "/admin/plugins/harbour/approve",
        json!({
            "version": "1.1.0",
            "capabilities": [],
            "consent_sha256": candidate["consent_sha256"],
            "password": PASSWORD,
        }),
        "/admin/themes",
    )
    .await;
    assert_redirect(&response, 302, "/admin/themes");
    let after = theme_prop(&mut visitor, "/", "Site/Home").await;
    assert_eq!(after["version"], json!("1.1.0"));
    assert_eq!(after["stylesheets"].as_array().expect("sheets").len(), 2);
    // Rolled back: the earlier version again.
    let response = send(
        &mut root,
        Method::POST,
        "/admin/plugins/harbour/rollback",
        json!({}),
        "/admin/themes",
    )
    .await;
    assert_redirect(&response, 302, "/admin/themes");
    assert_eq!(
        theme_prop(&mut visitor, "/", "Site/Home").await["version"],
        json!("1.0.0")
    );
}

#[corlith_db::test]
async fn a_broken_or_removed_theme_never_takes_the_site_down(db: Db) {
    let (key, public) = generate_keypair();
    let plugins = tempfile::tempdir().expect("plugin dir");
    let dir = plugins.path().to_owned();
    let app = app_with(db.clone(), {
        let public = public.clone();
        let dir = dir.clone();
        move |builder| {
            builder
                .plugins_dir(dir)
                .settings(|s| s.plugins.trusted_keys = vec![public])
        }
    })
    .await;
    let ctx = app.context().clone();
    admin(&ctx).await;
    let mut root = login(&app, "root").await;
    install_enabled(&mut root, &harbour(&key, |m| m, &[]), "harbour", true).await;
    // The theme's files change on disk behind the site's back: no longer what was verified.
    let sheet = dir
        .join("harbour")
        .join("1.0.0")
        .join("assets")
        .join("theme.css");
    std::fs::write(&sheet, b"a{color:red} /* tampered */").expect("tampered");
    ctx.themes.forget();
    let mut visitor = visitor(&app).await;
    // Every public page still renders, in the built-in look; so do error pages.
    assert_eq!(
        theme_prop(&mut visitor, "/", "Site/Home").await["id"],
        Value::Null
    );
    let missing = visitor.inertia_get("/no-such-page").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.page().props["theme"]["id"], Value::Null);
    assert_eq!(visitor.get("/login").await.status, StatusCode::OK);
    // A new process starts too (nothing is compiled at start).
    drop(app);
    let again = app_with(db, move |builder| {
        builder
            .plugins_dir(dir)
            .settings(|s| s.plugins.trusted_keys = vec![public])
    })
    .await;
    let mut visitor = visitor_of(&again).await;
    assert_eq!(
        theme_prop(&mut visitor, "/", "Site/Home").await["id"],
        Value::Null
    );
    // The themes page says why it cannot be used.
    admin_session_shows_problem(&again).await;
}

async fn visitor_of(app: &App) -> TestClient {
    visitor(app).await
}

async fn admin_session_shows_problem(app: &App) {
    let mut root = login(app, "root").await;
    let theme = row(&mut root, "harbour").await;
    assert_eq!(theme["usable"], json!(false));
    assert!(
        !theme["problems"].as_array().expect("problems").is_empty(),
        "{theme}"
    );
}

/// A 2 × 2 grey PNG.
fn png() -> Vec<u8> {
    use std::io::Write;
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffff_u32;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    let chunk = |out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&u32::try_from(data.len()).expect("small").to_be_bytes());
        let mut typed = kind.to_vec();
        typed.extend_from_slice(data);
        out.extend_from_slice(&typed);
        out.extend_from_slice(&crc32(&typed).to_be_bytes());
    };
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let row = [0u8, 128, 128, 128, 128, 128, 128];
    zlib.write_all(&[row, row].concat()).expect("compressed");
    let idat = zlib.finish().expect("compressed");
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 2, 8, 2, 0, 0, 0]);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}

async fn upload_image(client: &mut TestClient, visibility: &str) -> String {
    let mut body = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"visibility\"\r\n\r\n{visibility}\r\n"
    )
    .into_bytes();
    body.extend_from_slice(&multipart("file", "logo.png", &png()));
    let request = corlith_http::testing::request(Method::POST, "/admin/media")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header("accept", "application/json")
        .body(Body::from(body))
        .expect("request");
    let response = client.send(request).await;
    assert_eq!(response.status, StatusCode::CREATED, "{}", response.text());
    let created: Value = serde_json::from_str(&response.text()).expect("json");
    created["file"]["id"].as_str().expect("id").to_owned()
}

#[corlith_db::test]
async fn settings_are_typed_contrast_checked_and_audited(db: Db) {
    let (app, key) = trusted_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    install_enabled(&mut root, &harbour(&key, |m| m, &[]), "harbour", true).await;
    let settings = page(
        &mut root,
        "/admin/themes/harbour/settings",
        "Admin/Themes/Settings",
    )
    .await;
    assert_props(
        &settings,
        &[
            "package",
            "tokens",
            "dark",
            "dark_declared",
            "fonts",
            "options",
            "pairs",
            "minimum_contrast",
            "logo",
            "images",
        ],
    );
    assert_eq!(settings.props["minimum_contrast"], json!(4.5));
    let url = "/admin/themes/harbour/settings";

    // Hard to read: refused, nothing saved.
    let response = send(
        &mut root,
        Method::PUT,
        url,
        json!({ "tokens": { "text": "#f0f0f0" } }),
        url,
    )
    .await;
    let errors = errors_after(&mut root, &response, url).await;
    assert!(
        errors["tokens"]
            .as_str()
            .expect("contrast")
            .contains("contrast"),
        "{errors}"
    );
    // Not a colour, not a font, not an option, unknown keys: refused.
    for body in [
        json!({ "tokens": { "text": "red" } }),
        json!({ "tokens": { "body_font": "Comic Sans" } }),
        json!({ "options": { "density": "airy" } }),
        json!({ "tokens": { "text": "#000000; background: url(https://x)" } }),
        json!({ "script": "alert(1)" }),
    ] {
        let response = send(&mut root, Method::PUT, url, body.clone(), url).await;
        assert!(
            matches!(response.status.as_u16(), 302 | 303 | 422),
            "{body}: {}",
            response.status
        );
        assert_eq!(
            ctx.themes
                .settings(&name("harbour"))
                .await
                .expect("settings"),
            Default::default(),
            "{body}"
        );
    }
    // A private image is no logo; a public one is.
    let private = upload_image(&mut root, "private").await;
    let response = send(&mut root, Method::PUT, url, json!({ "logo": private }), url).await;
    let errors = errors_after(&mut root, &response, url).await;
    assert!(errors["logo"].is_string(), "{errors}");
    let public = upload_image(&mut root, "public").await;
    let mut visitor = visitor(&app).await;
    let before = theme_prop(&mut visitor, "/", "Site/Home").await;
    let response = send(
        &mut root,
        Method::PUT,
        url,
        json!({ "tokens": { "text": "#000000" }, "options": { "density": "compact", "banded_header": false }, "logo": public }),
        url,
    )
    .await;
    assert_redirect(&response, 303, url);
    let after = theme_prop(&mut visitor, "/", "Site/Home").await;
    assert_ne!(
        after["tokens"], before["tokens"],
        "a new token stylesheet address"
    );
    assert_eq!(after["classes"], json!(["theme-density-compact"]));
    assert_eq!(after["logo"]["url"], json!(format!("/files/{public}")));
    let tokens = visitor
        .get(after["tokens"].as_str().expect("tokens"))
        .await
        .text();
    assert!(tokens.contains("--corlith-text:#000000;"), "{tokens}");
    let audit = page(&mut root, "/admin/audit?action=theme.", "Admin/Audit/Index").await;
    assert!(
        audit.props["entries"]
            .to_string()
            .contains("theme.settings.update")
    );

    // From the audit log it is undone, and the undo undone, exactly (seventy-fifth review BP6).
    let operator =
        corlith_kernel::tools::Invoker::operator(&corlith_kernel::tools::OperatorKey::testing());
    let document = corlith_kernel::themes::settings_document(&name("harbour"));
    let saved = ctx.config.get(&document).await.expect("read");
    assert!(saved.is_some());
    for expected in [None, saved] {
        let query = corlith_kernel::governance::AuditQuery {
            action: Some("theme.settings.update".to_owned()),
            limit: 1,
            ..Default::default()
        };
        let newest = corlith_kernel::governance::audit_log(ctx, &query)
            .await
            .expect("log")
            .entries[0]
            .id;
        corlith_kernel::governance::undo::undo(ctx, &operator, newest)
            .await
            .expect("undone");
        assert_eq!(ctx.config.get(&document).await.expect("read"), expected);
    }
}

/// Thirty-first review X3, the recorded case: the theme's logo, chosen through the settings
/// route, is a use of its file. Past the grace period a collection (as the hourly job runs it)
/// keeps it, and the site still shows and serves it.
#[corlith_db::test]
async fn a_themes_logo_is_kept_by_garbage_collection(db: Db) {
    let clock = corlith_cache::ManualClock::fixed();
    let (key, public_key) = generate_keypair();
    let app = app_with(db, {
        let clock = clock.clone();
        move |builder| {
            builder
                .clock(clock)
                .settings(|s| s.plugins.trusted_keys = vec![public_key])
        }
    })
    .await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    install_enabled(&mut root, &harbour(&key, |m| m, &[]), "harbour", true).await;
    let url = "/admin/themes/harbour/settings";
    let logo = upload_image(&mut root, "public").await;
    let response = send(&mut root, Method::PUT, url, json!({ "logo": logo }), url).await;
    assert_redirect(&response, 303, url);
    // Thirty-second review (tests that do not prove their claim): the save itself records the
    // use, right away — not the reading of configuration before a collection, which would keep
    // the logo too and so could not tell.
    let logo_id = uuid::Uuid::parse_str(&logo).expect("an id");
    let references = ctx.media.files().references(logo_id).await.expect("read");
    assert!(
        references
            .iter()
            .any(|reference| reference.entity_type == "~config"
                && reference.field_name == corlith_media::KEPT),
        "the settings save recorded no use of the logo: {references:?}"
    );
    clock.advance(std::time::Duration::from_secs(7 * 3600));
    corlith_kernel::file_uses::collect(ctx)
        .await
        .expect("collected");
    let mut visitor = visitor(&app).await;
    let theme = theme_prop(&mut visitor, "/", "Site/Home").await;
    assert_eq!(
        theme["logo"]["url"],
        json!(format!("/files/{logo}")),
        "{theme}"
    );
    let served = visitor.get(&format!("/files/{logo}")).await;
    assert_eq!(
        served.status,
        StatusCode::OK,
        "the logo's file was collected"
    );
    assert!(
        served.body.starts_with(b"\x89PNG"),
        "the logo's bytes are gone"
    );
    // Nor can it be deleted through the library while it is the logo.
    let media = format!("/admin/media/{logo}");
    let response = send(&mut root, Method::DELETE, &media, json!({}), &media).await;
    assert_redirect(&response, 303, &media);
    assert_eq!(
        visitor.get(&format!("/files/{logo}")).await.status,
        StatusCode::OK,
        "the logo's file was deleted through the library"
    );
}

#[corlith_db::test]
async fn only_theme_administrators_choose_the_theme(db: Db) {
    let (app, key) = trusted_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "editor", &["admin.access"]).await;
    user(ctx, "eddie", &["editor"]).await;
    let mut root = login(&app, "root").await;
    install_enabled(&mut root, &harbour(&key, |m| m, &[]), "harbour", false).await;
    let mut eddie = login(&app, "eddie").await;
    assert_eq!(
        eddie.inertia_get("/admin/themes").await.status,
        StatusCode::FORBIDDEN
    );
    let response = send(
        &mut eddie,
        Method::PUT,
        "/admin/themes/site",
        json!({ "theme": "harbour" }),
        "/admin",
    )
    .await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    let response = send(
        &mut eddie,
        Method::PUT,
        "/admin/themes/harbour/settings",
        json!({}),
        "/admin",
    )
    .await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    assert_eq!(ctx.themes.site_theme().await.expect("site").active, None);
    // Not a running theme: refused for everyone.
    let response = send(
        &mut root,
        Method::PUT,
        "/admin/themes/site",
        json!({ "theme": "nothing" }),
        "/admin/themes",
    )
    .await;
    let errors = errors_after(&mut root, &response, "/admin/themes").await;
    assert!(errors["theme"].is_string(), "{errors}");
}
