//! Exploit tests for the thirteenth security review through HTTP, on every backend. Each test
//! failed against the code the review read and passes with its fix.

mod common;

use axum::body::Body;
use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::Principal;
use corlith_db::Db;
use corlith_entity::{FieldDefinition, Subtype};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::governance::Actor;
use corlith_kernel::language::translation;
use corlith_kernel::language::{self, Direction, Language, LanguageSettings};
use corlith_kernel::{App, AppContext, EntityEdit};
use corlith_plugin::{Package, generate_keypair};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};

fn edit(title: &str, published: bool, fields: Value) -> EntityEdit {
    let Value::Object(fields) = fields else {
        panic!("an object")
    };
    EntityEdit {
        title: title.to_owned(),
        published,
        fields,
    }
}

async fn root(ctx: &AppContext) -> Principal {
    let user = admin(ctx).await;
    ctx.access
        .principal_for(Some(user.id))
        .await
        .expect("principal")
}

// -- D1 -------------------------------------------------------------------------------------

/// D1: a takedown did not take down: an unpublished item stayed public in French, at its
/// French address and in the French sitemap.
#[corlith_db::test]
async fn d1_a_takedown_takes_every_language_down(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let mut settings = LanguageSettings::default();
    settings.languages.push(Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("languages");
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("story"), "Story")
                .with_field(
                    FieldDefinition::new(name("summary"), "Summary", name("text"))
                        .per_language(true),
                )
                .with_field(FieldDefinition::new(name("code"), "Code", name("text"))),
        )
        .await
        .expect("subtype");
    let root = root(ctx).await;
    let original = ctx
        .entity_access
        .create(
            &root,
            name("content"),
            name("story"),
            edit("Hello", true, json!({ "code": "SECRET" })),
        )
        .await
        .expect("story");
    translation::add(
        ctx,
        &root,
        original.id,
        "fr",
        None,
        edit("Bonjour", true, json!({ "summary": "Salut" })),
    )
    .await
    .expect("translated");
    let mut visitor = visitor(&app).await;
    let french = format!("/fr/content/{}", original.id);
    assert_eq!(visitor.get(&french).await.status, StatusCode::OK);
    let stored = ctx.entities.get_raw(original.id).await.expect("original");
    ctx.entity_access
        .update(
            &root,
            original.id,
            stored.revision_id,
            edit("Hello", false, json!({ "code": "SECRET" })),
        )
        .await
        .expect("taken down");
    let page = visitor.get(&french).await;
    assert_eq!(
        page.status,
        StatusCode::NOT_FOUND,
        "D1: the French version of a taken-down item is still public"
    );
    assert!(!page.text().contains("SECRET"));
    let map = visitor.get("/fr/sitemap/1.xml").await.text();
    assert!(
        !map.contains(&original.id.to_string()),
        "D1: the French sitemap still lists it: {map}"
    );
}

/// D20: with `Accept-Language` choosing, a page answered in the site language (no header, or
/// one naming nothing usable) carried no `Vary: Accept-Language`, so a shared cache served it
/// to every language.
#[corlith_db::test]
async fn d20_pages_vary_by_the_header_whenever_it_may_choose(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let mut settings = LanguageSettings::default();
    settings.languages.push(Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    settings.resolution.accept_language = true;
    language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("languages");
    let mut visitor = visitor(&app).await;
    for header in [None, Some("de")] {
        let mut request = corlith_http::testing::inertia_get("/", visitor.version());
        if let Some(header) = header {
            request = request.header("accept-language", header);
        }
        let response = visitor
            .send(request.body(Body::empty()).expect("request"))
            .await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.text());
        let vary = response.header_all("vary").join(", ").to_ascii_lowercase();
        assert!(
            vary.contains("accept-language"),
            "D20: {header:?}: the page does not vary by the header: {vary}"
        );
    }
}

// -- D11 ------------------------------------------------------------------------------------

/// D11: the schedule form bound a schedule to whatever revision was current when it arrived.
#[corlith_db::test]
async fn d11_the_schedule_form_refuses_a_revision_its_author_did_not_see(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("story"), "Story"),
        )
        .await
        .expect("subtype");
    let root = root(ctx).await;
    let item = ctx
        .entity_access
        .create(
            &root,
            name("content"),
            name("story"),
            edit("Later", false, json!({})),
        )
        .await
        .expect("story");
    let base = format!("/admin/content/content/{}", item.id);
    let edit_page = format!("{base}/edit");
    let mut client = login(&app, "root").await;
    let form = client.inertia_get(&edit_page).await.page();
    let seen = form.props["schedule"]["revision_id"].clone();
    assert_eq!(seen, json!(item.revision_id));
    // Someone else saves meanwhile.
    ctx.entity_access
        .update(
            &root,
            item.id,
            item.revision_id,
            edit("Changed", false, json!({})),
        )
        .await
        .expect("changed");
    let response = send(
        &mut client,
        Method::PUT,
        &format!("{base}/schedule"),
        json!({ "publish_at": "2030-06-01T12:00", "unpublish_at": "", "revision_id": seen }),
        &edit_page,
    )
    .await;
    let errors = errors_after(&mut client, &response, &edit_page).await;
    assert!(
        errors.get("revision_id").is_some(),
        "D11: a schedule was set on a version its author never saw: {errors}"
    );
    assert!(
        corlith_kernel::editorial::schedule::pending_for(ctx, item.id)
            .await
            .expect("pending")
            .is_empty()
    );
}

// -- D10 ------------------------------------------------------------------------------------

/// D10: `placements.administer` controls the text and links on every credential page, but was
/// not a restricted permission.
#[corlith_db::test]
async fn d10_placing_pieces_is_a_restricted_permission(db: Db) {
    let app = app(db).await;
    let permission = app
        .context()
        .permissions
        .get(corlith_kernel::themes::placements::PLACEMENTS_ADMINISTER)
        .expect("declared");
    assert!(
        permission.restricted,
        "D10: placements.administer is not restricted"
    );
}

// -- themes ---------------------------------------------------------------------------------

const BOUNDARY: &str = "corlith-theme-boundary";

fn harbour_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes/harbour")
}

/// The default theme's package, signed by `key`.
fn harbour(key: &SigningKey) -> Vec<u8> {
    let source = Package::from_dir(&harbour_dir()).expect("the default theme reads");
    let mut package =
        Package::new(source.manifest_bytes().to_vec(), Vec::new()).expect("valid theme");
    for (path, bytes) in source.assets() {
        package.insert_asset(path, bytes.clone()).expect("asset");
    }
    package.sign(key);
    package.to_archive().expect("archive")
}

async fn trusted_app(db: Db) -> (App, SigningKey) {
    let (key, public) = generate_keypair();
    let app = app_with(db, move |builder| {
        builder.settings(|s| s.plugins.trusted_keys = vec![public])
    })
    .await;
    (app, key)
}

async fn upload(client: &mut TestClient, package: &[u8]) -> TestResponse {
    let mut body = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"package\"; filename=\"theme.tar.gz\"\r\n\
         Content-Type: application/octet-stream\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(package);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    let request = corlith_http::testing::inertia(Method::POST, "/admin/plugins", client.version())
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header("referer", "http://localhost:8080/admin/themes")
        .body(Body::from(body))
        .expect("request");
    client.send(request).await
}

/// Install (as `root`, through the admin) and enable the default theme, then make it the
/// site's theme when `use_it`.
async fn install_harbour(client: &mut TestClient, key: &SigningKey, use_it: bool) {
    let response = upload(client, &harbour(key)).await;
    assert_redirect(&response, 302, "/admin/themes");
    let listed = page(client, "/admin/themes", "Admin/Themes/Index").await;
    let theme = listed.props["themes"]
        .as_array()
        .expect("themes")
        .iter()
        .find(|theme| theme["package"]["id"] == json!("harbour"))
        .cloned()
        .expect("listed");
    let response = send(
        client,
        Method::POST,
        "/admin/plugins/harbour/enable",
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
            json!({ "theme": "harbour" }),
            "/admin/themes",
        )
        .await;
        assert_redirect(&response, 303, "/admin/themes");
    }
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

/// D9 originally kept theme fonts off credential pages. Those pages now take the same
/// token sheet and theme stylesheets as the rest of the site, so sign-in matches.
#[corlith_db::test]
async fn d9_credential_pages_link_the_site_theme(db: Db) {
    let (app, key) = trusted_app(db).await;
    admin(app.context()).await;
    let mut root = login(&app, "root").await;
    install_harbour(&mut root, &key, true).await;
    let mut visitor = visitor(&app).await;
    let login_page = page(&mut visitor, "/login", "Auth/Login").await;
    let tokens = login_page.props["theme"]["tokens"]
        .as_str()
        .expect("a token sheet")
        .to_owned();
    let mut expected = vec![tokens.clone()];
    expected.extend(
        login_page.props["theme"]["stylesheets"]
            .as_array()
            .expect("stylesheets")
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned),
    );
    assert_eq!(linked_styles(&mut visitor, "/login").await, expected);
    let sheet = visitor.get(&tokens).await;
    assert_eq!(sheet.status, StatusCode::OK);
    assert!(sheet.text().contains("--corlith-accent:"));
}

/// D15: an unauthenticated request naming any running theme made the process compile it.
#[corlith_db::test]
async fn d15_a_request_never_compiles_a_theme_that_is_not_the_sites(db: Db) {
    let (app, key) = trusted_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    install_harbour(&mut root, &key, false).await;
    let theme = name("harbour");
    let sheet = ctx
        .themes
        .compiled(&theme)
        .await
        .expect("compiles")
        .stylesheet_urls()
        .into_iter()
        .next()
        .expect("a stylesheet");
    ctx.themes.forget();
    let mut visitor = visitor(&app).await;
    assert_eq!(
        visitor.get(&sheet).await.status,
        StatusCode::NOT_FOUND,
        "D15: a request compiled a theme that is not the site's"
    );
    // The site's own theme is compiled on demand.
    corlith_kernel::themes::changes::use_theme(ctx, &Actor::testing_operator(), Some(&theme))
        .await
        .expect("used");
    ctx.themes.forget();
    assert_eq!(visitor.get(&sheet).await.status, StatusCode::OK);
}

/// D16, D17: a disabled theme's files stayed served, and the site's choice of a theme outlived
/// the package (a package installed later under the same id went live unseen).
#[corlith_db::test]
async fn d16_d17_a_removed_theme_is_neither_served_nor_chosen(db: Db) {
    let (app, key) = trusted_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    install_harbour(&mut root, &key, true).await;
    let theme = name("harbour");
    let mut visitor = visitor(&app).await;
    let home = page(&mut visitor, "/", "Site/Home").await;
    let sheet = home.props["theme"]["stylesheets"][0]
        .as_str()
        .expect("a stylesheet")
        .to_owned();
    assert_eq!(visitor.get(&sheet).await.status, StatusCode::OK);
    corlith_kernel::governance::plugins::disable(
        ctx,
        &Actor::testing_operator(),
        None,
        &theme,
        Some(&(&ctx.plugins.removal(&theme).await.expect("items")).into()),
    )
    .await
    .expect("disabled");
    assert_eq!(
        visitor.get(&sheet).await.status,
        StatusCode::NOT_FOUND,
        "D16: a disabled theme's file is still served"
    );
    corlith_kernel::governance::plugins::uninstall(
        ctx,
        &Actor::testing_operator(),
        None,
        &theme,
        Some(&(&ctx.plugins.removal(&theme).await.expect("items")).into()),
    )
    .await
    .expect("uninstalled");
    assert_eq!(
        ctx.themes.site_theme().await.expect("site theme").active,
        None,
        "D17: the site's theme choice outlived the package"
    );
    // Importing the choice of a theme that is not running is refused.
    let dir = tempfile::tempdir().expect("dir");
    corlith_kernel::config_transfer::export_to_dir(ctx, &Actor::testing_operator(), dir.path())
        .await
        .expect("exported");
    std::fs::write(
        dir.path()
            .join(format!("{}.yml", corlith_kernel::themes::SITE_DOCUMENT)),
        "active: harbour\n",
    )
    .expect("written");
    let imported = corlith_kernel::governance::import_config(
        ctx,
        &Actor::testing_operator(),
        corlith_kernel::config_transfer::Documents::from_dir(dir.path()).expect("documents"),
        false,
    )
    .await;
    assert!(
        imported.is_err(),
        "D17: an import chose a theme that is not running: {imported:?}"
    );
    assert_eq!(ctx.themes.site_theme().await.expect("site").active, None);
}
