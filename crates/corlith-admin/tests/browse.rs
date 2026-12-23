//! Browsing for plugins in the admin: from the first look to the review of a fetched plugin, as
//! an administrator and as somebody who is none. The catalogue is in a folder; what a site does
//! with one from another server is in `corlith-kernel/tests/browse.rs`.

mod common;

use std::collections::BTreeMap;
use std::path::Path;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_http::testing::TestClient;
use corlith_kernel::App;
use corlith_plugin::catalogue::{
    Catalogue, Emblem, Entry, Picture, Release, SignedCatalogue, sha256,
};
use corlith_plugin::testing::example_guest;
use corlith_plugin::{Package, generate_keypair};
use serde_json::{Value, json};

const BROWSE: &str = "/admin/browse-plugins";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\npicture";

struct Site {
    app: App,
    folder: tempfile::TempDir,
    list: ed25519_dalek::SigningKey,
    publisher: (ed25519_dalek::SigningKey, String),
}

impl Site {
    async fn new(db: Db) -> Self {
        let folder = tempfile::tempdir().expect("folder");
        let (list, key) = generate_keypair();
        let publisher = generate_keypair();
        let (address, trusted) = (
            folder.path().to_str().expect("text").to_owned(),
            publisher.1.clone(),
        );
        let app = app_with(db, |builder| {
            builder.settings(move |settings| {
                settings.plugins.catalogue.address = address;
                settings.plugins.catalogue.keys = vec![key];
                settings.plugins.trusted_keys = vec![trusted];
                settings.plugins.call_timeout_ms = 60_000;
            })
        })
        .await;
        Self {
            app,
            folder,
            list,
            publisher,
        }
    }

    fn entry(&self, id: &str, versions: &[&str]) -> Entry {
        let versions = versions.iter().map(|version| {
            let manifest = format!(
                "id = \"{id}\"\nname = \"The {id}\"\nversion = \"{version}\"\napi_version = \"0.3\"\ncapabilities = [\"log\", \"kv\"]\n"
            );
            let wasm = example_guest("hello").unwrap_or_else(|error| panic!("{error}"));
            let mut package = Package::new(manifest.into_bytes(), wasm).expect("package");
            package.sign_published(&self.publisher.0, 1);
            let bytes = package.to_archive().expect("packs");
            let path = format!("{id}-{version}.tar.gz");
            self.write(&path, &bytes);
            Release {
                version: version.parse().expect("version"),
                path,
                size: bytes.len() as u64,
                sha256: sha256(&bytes),
                publisher: self.publisher.1.clone(),
                interface: "0.3".into(),
                corlith: "*".parse().expect("range"),
                needs: BTreeMap::new(),
                uses: BTreeMap::new(),
                released_at: 1,
                news: vec!["New".into()],
                capabilities: vec!["log".into(), "kv".into()],
                security: *version != "1.0.0",
                withdrawn: None,
            }
        });
        Entry {
            id: name(id),
            name: format!("The {id}"),
            summary: "<b>Greets</b>.".into(),
            author: "Example".into(),
            license: "MIT".into(),
            categories: vec!["Content".into()],
            keywords: Vec::new(),
            page: Some("/plugins/fair".into()),
            emblem: Some(Emblem::new(PNG).expect("emblem")),
            pictures: vec![Picture {
                path: "a.png".into(),
                size: PNG.len() as u64,
                sha256: sha256(PNG),
                alt: "A greeting".into(),
            }],
            texts: Default::default(),
            versions: versions.collect(),
        }
    }

    fn write(&self, path: &str, bytes: &[u8]) {
        let path: &Path = &self.folder.path().join(path);
        std::fs::write(path, bytes).expect("writes");
    }

    fn publish(&self, sequence: u64, plugins: Vec<Entry>) {
        let catalogue = Catalogue {
            format: 1,
            name: "A folder".into(),
            charter: 0,
            sequence,
            issued_at: u64::try_from(chrono::Utc::now().timestamp()).expect("after 1970"),
            withdrawn_publishers: Vec::new(),
            publishers: Vec::new(),
            plugins,
        };
        let keys = std::slice::from_ref(&self.list);
        let file = SignedCatalogue::sign(&catalogue, keys, None).expect("signs");
        self.write("index.json", &file.to_bytes().expect("bytes"));
    }
}

async fn post(
    client: &mut TestClient,
    path: &str,
    body: Value,
) -> corlith_http::testing::TestResponse {
    send(client, Method::POST, path, body, BROWSE).await
}

#[corlith_db::test]
async fn from_the_first_look_to_the_review_of_an_update(db: Db) {
    let site = Site::new(db).await;
    site.write("a.png", PNG);
    site.publish(1, vec![site.entry("fair", &["1.0.0"])]);
    admin(site.app.context()).await;
    // Signed in, but without the proof a privileged change needs.
    let mut root = sign_in(&site.app, "root").await;

    // Nothing is there, and the page says where the list would come from.
    let first = page(&mut root, BROWSE, "Admin/Plugins/Browse").await;
    assert_props(
        &first,
        &[
            "shelf",
            "ledger_key",
            "query",
            "categories",
            "plugins",
            "unlisted",
            "total",
            "limit",
            "offset",
        ],
    );
    assert_eq!(first.props["shelf"]["opened"], false);
    assert_eq!(first.props["total"], 0);
    let look = format!("{BROWSE}/look-again");
    let early = post(&mut root, &look, json!({ "open": false })).await;
    assert_eq!(early.status, StatusCode::FORBIDDEN, "not opened yet");
    let opened = post(&mut root, &look, json!({ "open": true })).await;
    assert_redirect(&opened, 302, BROWSE);

    let listed = page(
        &mut root,
        &format!("{BROWSE}?q=greets"),
        "Admin/Plugins/Browse",
    )
    .await;
    let card = &listed.props["plugins"][0];
    assert_eq!(
        card["state"],
        json!({ "kind": "available", "version": "1.0.0", "before": false })
    );
    assert_eq!(card["summary"], "<b>Greets</b>.", "text, as it stands");
    let none = page(
        &mut root,
        &format!("{BROWSE}?category=Forms"),
        "Admin/Plugins/Browse",
    )
    .await;
    assert_eq!(none.props["total"], 0);

    let shown = page(
        &mut root,
        &format!("{BROWSE}/fair"),
        "Admin/Plugins/BrowsePlugin",
    )
    .await;
    let plugin = &shown.props["plugin"];
    assert_eq!(plugin["shown"]["asks"].as_array().map(Vec::len), Some(2));
    assert_eq!(plugin["page"], Value::Null, "a folder has no site");
    let missing = root.inertia_get(&format!("{BROWSE}/other")).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    // Pictures come from this server, as pictures and nothing else.
    for src in [&card["emblem"], &plugin["pictures"][0]["src"]] {
        let picture = root.get(src.as_str().expect("an address")).await;
        assert_eq!(picture.status, StatusCode::OK);
        assert_eq!(picture.header("content-type"), Some("image/png"));
        assert_eq!(picture.header("x-content-type-options"), Some("nosniff"));
        let policy = picture
            .header("content-security-policy")
            .unwrap_or_default();
        assert!(policy.contains("sandbox"), "{policy}");
    }

    // The same step-up as an uploaded file, then the same review.
    let install = format!("{BROWSE}/fair/install");
    let asked = post(&mut root, &install, json!({ "version": "1.0.0" })).await;
    let errors = errors_after(&mut root, &asked, BROWSE).await;
    assert!(errors.get("step_up").is_some(), "{errors}");
    step_up(&mut root).await;
    let wrong = post(&mut root, &install, json!({ "version": "2.0.0" })).await;
    let errors = errors_after(&mut root, &wrong, BROWSE).await;
    assert!(errors.get("plugin").is_some(), "{errors}");
    let fetched = post(&mut root, &install, json!({ "version": "1.0.0" })).await;
    assert_redirect(&fetched, 302, "/admin/plugins/fair?review");
    let plugins = page(&mut root, "/admin/plugins", "Admin/Plugins/Index").await;
    assert_eq!(plugins.props["plugins"][0]["status"], "installed");
    assert_eq!(plugins.props["plugin_news"], Value::Null);
    assert_eq!(plugins.props["browse"], true);

    // A newer version: the line says so, on both pages.
    site.publish(2, vec![site.entry("fair", &["1.1.0", "1.0.0"])]);
    post(&mut root, &look, json!({ "open": false })).await;
    for (path, component) in [
        ("/admin/plugins", "Admin/Plugins/Index"),
        ("/admin", "Admin/Dashboard"),
    ] {
        let shown = page(&mut root, path, component).await;
        let news = &shown.props["plugin_news"];
        assert_eq!(news["updates"][0]["version"], "1.1.0", "{path}");
        assert_eq!(news["updates"][0]["security"], true, "{path}");
    }
    let chosen = post(
        &mut root,
        &format!("{BROWSE}/once-a-day"),
        json!({ "daily": true }),
    )
    .await;
    assert_redirect(&chosen, 302, BROWSE);
    let shown = page(&mut root, BROWSE, "Admin/Plugins/Browse").await;
    assert_eq!(shown.props["shelf"]["daily"], true);
}

#[corlith_db::test]
async fn whoever_may_not_administer_plugins_sees_none_of_it(db: Db) {
    let site = Site::new(db).await;
    site.publish(1, vec![site.entry("fair", &["1.1.0", "1.0.0"])]);
    let ctx = site.app.context();
    admin(ctx).await;
    let mut root = login(&site.app, "root").await;
    let look = format!("{BROWSE}/look-again");
    post(&mut root, &look, json!({ "open": true })).await;
    role(ctx, "writer", &["admin.access"]).await;
    user(ctx, "writer", &["writer"]).await;
    let mut writer = login(&site.app, "writer").await;
    let dashboard = page(&mut writer, "/admin", "Admin/Dashboard").await;
    assert_eq!(dashboard.props["plugin_news"], Value::Null);
    for path in [
        BROWSE.to_owned(),
        format!("{BROWSE}/fair"),
        format!("{BROWSE}/fair/emblem"),
        format!("{BROWSE}/listed-pictures/{}", sha256(PNG)),
    ] {
        let answer = writer.inertia_get(&path).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{path}");
    }
    for (path, body) in [
        (look, json!({ "open": true })),
        (format!("{BROWSE}/once-a-day"), json!({ "daily": true })),
        (
            format!("{BROWSE}/fair/install"),
            json!({ "version": "1.1.0" }),
        ),
    ] {
        let answer = post(&mut writer, &path, body).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{path}");
    }
}

#[corlith_db::test]
async fn pages_have_twenty_four_plugins_and_the_last_is_never_past_the_end(db: Db) {
    let site = Site::new(db).await;
    let template = site.entry("fair", &["1.0.0"]);
    let plugins = (0..30).map(|n| {
        let mut entry = template.clone();
        entry.id = name(&format!("p{n}"));
        entry.name = format!("Plugin {n:02}");
        entry
    });
    site.publish(1, plugins.collect());
    admin(site.app.context()).await;
    let mut root = login(&site.app, "root").await;
    post(
        &mut root,
        &format!("{BROWSE}/look-again"),
        json!({ "open": true }),
    )
    .await;
    for (asked, offset, shown) in [("0", 0, 24), ("24", 24, 6), ("9000", 24, 6), ("-1", 0, 24)] {
        let listed = page(
            &mut root,
            &format!("{BROWSE}?offset={asked}"),
            "Admin/Plugins/Browse",
        )
        .await;
        assert_eq!(listed.props["offset"], offset, "{asked}");
        assert_eq!(
            listed.props["plugins"].as_array().map(Vec::len),
            Some(shown)
        );
        assert_eq!(listed.props["total"], 30);
    }
}
