//! The page behind a package's preview link through the whole HTTP stack: what it shows of an
//! item nobody published, its private file under the same signed address and under no other,
//! how it is sent, and that a package brings no content type its administrator may not make.

mod common;

use std::collections::BTreeSet;

use axum::http::StatusCode;
use common::*;
use corlith_db::Db;
use corlith_entity::{FieldDefinition, Subtype};
use corlith_http::testing::TestClient;
use corlith_kernel::governance::Actor;
use corlith_kernel::governance::plugins::{enable, install};
use corlith_kernel::media::NewUpload;
use corlith_kernel::ssr::testing::FakeRenderService;
use corlith_kernel::{App, AppContext, EntityEdit};
use corlith_media::Visibility;
use corlith_plugin::testing::{example_guest, examples_dir};
use corlith_plugin::{Package, PluginPrincipal, PluginRequest};
use serde_json::{Value, json};
use uuid::Uuid;

fn scribe(adjust: impl Fn(String) -> String) -> Vec<u8> {
    let manifest = std::fs::read_to_string(examples_dir().join("scribe/plugin.toml"));
    let wasm = example_guest("scribe").unwrap_or_else(|error| panic!("{error}"));
    Package::new(adjust(manifest.expect("manifest")).into_bytes(), wasm)
        .expect("a package")
        .to_archive()
        .expect("packs")
}

async fn site(db: Db) -> App {
    site_drawn_by(db, None).await
}

/// `site`, with its public pages drawn on the server by the render service at `service`.
async fn site_drawn_by(db: Db, service: Option<String>) -> App {
    app_with(db, |builder| {
        builder.settings(|settings| {
            if let Some(url) = service {
                settings.ssr.enabled = true;
                settings.ssr.url = url;
            }
            settings.plugins.allow_unsigned = true;
            settings.plugins.call_timeout_ms = 60_000;
        })
    })
    .await
}

async fn hire(ctx: &AppContext, actor: &Actor, package: &[u8]) -> corlith_core::Result<()> {
    let installed = install(ctx, &Actor::testing_operator(), package).await?;
    let granted: BTreeSet<_> = installed.manifest.capabilities.iter().cloned().collect();
    let consent = &installed.consent_sha256;
    enable(
        ctx,
        actor,
        Some(PASSWORD),
        &name("scribe"),
        granted,
        consent,
        &[],
    )
    .await?;
    Ok(())
}

async fn tell(ctx: &AppContext, call: Value) -> Value {
    let request = PluginRequest {
        method: "POST".into(),
        path: "call".into(),
        body: call.to_string().into_bytes(),
        principal: PluginPrincipal {
            user_id: None,
            permissions: BTreeSet::from(["plugin.scribe.call".to_owned()]),
        },
        ..PluginRequest::default()
    };
    let response = ctx.plugins.handle_request(&name("scribe"), request).await;
    serde_json::from_slice(&response.expect("answers").body).expect("JSON")
}

/// A private text file.
async fn file(ctx: &AppContext, words: &str) -> Uuid {
    let owner = match ctx.users.find_by_username("root").await.expect("reads") {
        Some(owner) => owner,
        None => admin(ctx).await,
    };
    let principal = ctx
        .access
        .principal_for(Some(owner.id))
        .await
        .expect("root");
    let upload = NewUpload {
        filename: "secret.txt".into(),
        declared_type: None,
        visibility: Visibility::Private,
    };
    let actor = Actor::unattended(owner.id);
    ctx.media
        .upload(ctx, &principal, &actor, None, upload, words.as_bytes())
        .await
        .expect("uploads")
        .id
}

#[corlith_db::test]
async fn a_link_shows_the_draft_and_its_private_file_and_nothing_else(db: Db) {
    let service = FakeRenderService::start().await.expect("render service");
    let app = site_drawn_by(db, Some(service.url())).await;
    let ctx = app.context();
    let story = Subtype::new(name("content"), name("story"), "Story")
        .with_field(FieldDefinition::new(name("paper"), "Paper", name("file")));
    let operator = Actor::testing_operator();
    ctx.entity_access
        .create_subtype(&operator, story)
        .await
        .expect("subtype");
    hire(ctx, &operator, &scribe(|manifest| manifest))
        .await
        .expect("enables");
    let (paper, other) = (file(ctx, "the plan").await, file(ctx, "another").await);
    let root = ctx.users.find_by_username("root").await.expect("reads");
    let root = ctx.access.principal_for(root.map(|root| root.id)).await;
    let edit = EntityEdit {
        title: "Not out yet".to_owned(),
        fields: serde_json::Map::from_iter([("paper".to_owned(), json!({ "file_id": paper }))]),
        published: false,
    };
    let (kind, story, root) = (name("content"), name("story"), root.expect("root"));
    let made = ctx.entity_access.create(&root, kind, story, edit).await;
    let item = made.expect("a draft").id;

    let until = chrono::Utc::now() + chrono::TimeDelta::days(3);
    let until = until.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let link = tell(ctx, json!({"do": "preview", "id": item, "until": until})).await;
    let address = link["ok"]["address"]
        .as_str()
        .unwrap_or_else(|| panic!("{link}"));
    let (path, query) = address.split_once('?').expect("signed");

    let mut visitor = TestClient::new(app.router());
    // The draft itself stays hidden.
    let direct = visitor.get(&format!("/content/{item}")).await;
    assert_eq!(direct.status, StatusCode::NOT_FOUND);
    // Whole without scripts, and kept no longer for it.
    let drawn = visitor.get(address).await;
    assert!(
        drawn.text().contains("<h1>Site/Entity</h1>"),
        "{}",
        drawn.text()
    );
    assert_eq!(drawn.header("cache-control"), Some("no-store"));
    assert_eq!(drawn.header("referrer-policy"), Some("no-referrer"));
    let response = visitor.inertia_get(address).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    assert_eq!(response.header("cache-control"), Some("no-store"));
    assert_eq!(response.header("referrer-policy"), Some("no-referrer"));
    assert_eq!(response.header("x-robots-tag"), Some("noindex, nofollow"));
    assert!(
        response.header_all("set-cookie").is_empty(),
        "sets no cookie"
    );
    let page = response.page();
    assert_eq!(page.component, "Site/Entity");
    assert_eq!(page.props["entity"]["title"], "Not out yet");
    let shown = &page.props["media"][paper.to_string()];
    let own = shown["url"].as_str().expect("an address").to_owned();
    assert!(own.starts_with(path), "{own}");
    assert!(
        !page
            .props
            .get("display")
            .expect("a tree")
            .to_string()
            .contains("/files/")
    );

    let served = visitor.get(&own).await;
    assert_eq!(
        (served.status, served.text().as_str()),
        (StatusCode::OK, "the plan")
    );
    assert_eq!(served.header("cache-control"), Some("no-store"));
    // Not at its ordinary address, nor without the signature; nor any other file with it.
    for refused in [
        format!("/files/{paper}"),
        format!("{path}/files/{paper}"),
        format!("{path}/files/{other}?{query}"),
        path.to_owned(),
        address.replace("sig=", "sig=A"),
    ] {
        let response = visitor.get(&refused).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{refused}");
    }
    // The site's own file address takes no other signature.
    let response = visitor.get(&format!("/files/{paper}?{query}")).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    let withdrawn = tell(ctx, json!({"do": "withdraw", "id": link["ok"]["id"]})).await;
    assert_eq!(withdrawn["ok"], true);
    for gone in [address, own.as_str()] {
        assert_eq!(visitor.get(gone).await.status, StatusCode::NOT_FOUND);
    }
}

#[corlith_db::test]
async fn attack_a_plugin_administrator_cannot_change_the_structure_with_a_package(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    role(ctx, "plugins", &["admin.access", "plugin.administer"]).await;
    let limited = user(ctx, "pat", &["plugins"]).await;
    let package = scribe(|manifest| {
        let start = manifest.find("capabilities = [").expect("capabilities");
        let end = start + manifest[start..].find(']').expect("the end");
        // Only the types: what stands beside the content editor needs grants of its own.
        let parts = manifest.find("[[panels]]").expect("panels");
        let routes = manifest.find("[[routes]]").expect("routes");
        let (before, types) = (&manifest[..start], &manifest[end..parts]);
        let rest = &manifest[routes..];
        format!("{before}capabilities = [{types}{rest}").replace("[records.kept]", "")
    });
    let refused = hire(ctx, &Actor::unattended(limited.id), &package).await;
    assert!(
        matches!(refused, Err(corlith_core::Error::AccessDenied(_))),
        "{refused:?}"
    );
    let event = ctx.subtypes.get(&name("content"), &name("event")).await;
    assert!(event.is_err());
}
