//! Interface 0.3 in the kernel: secret settings at rest, in exports, in imports and after a key
//! reset, and what the services and entry points that are not there yet answer. The plugin
//! installed here is a component whose functions only trap, so no guest is built.

use std::collections::BTreeMap;

use corlith_core::{Error, Identifier};
use corlith_db::Db;
use corlith_entity::REDACTED;
use corlith_kernel::config_transfer::{self, Documents, export_documents};
use corlith_kernel::governance::plugins::{install, save_settings};
use corlith_kernel::governance::{Actor, SiteKeyName, import_config, reset_site_key};
use corlith_kernel::host::KernelHost;
use corlith_kernel::{App, AppBuilder, AppContext};
use corlith_plugin::{Host, PluginRequest};
use serde_json::{Value, json};

#[path = "../../corlith-plugin/tests/common/dummy.rs"]
mod dummy;

const API_KEY: &str = "plugin.shop.api_key";
const MANIFEST: &str = r#"
id = "shop"
name = "Shop"
version = "1.0.0"
api_version = "0.3"
capabilities = ["config:read"]

[config.api_key]
type = "secret"
title = "API key"

[config.api_key_name]
type = "text"
title = "What the key is called"

[config.other_key]
type = "secret"
title = "Another key"
"#;

fn shop() -> Identifier {
    Identifier::new("shop").expect("id")
}

async fn app(db: Db) -> App {
    let app = AppBuilder::testing(db)
        .settings(|settings| settings.plugins.allow_unsigned = true)
        .build()
        .await
        .expect("builds");
    let wasm = dummy::component(include_str!("../../../wit/plugin.wit"));
    let bytes = corlith_plugin::Package::new(MANIFEST.into(), wasm)
        .expect("a package")
        .to_archive()
        .expect("packs");
    install(app.context(), &Actor::testing_operator(), &bytes)
        .await
        .expect("installs");
    app
}

async fn save(ctx: &AppContext, key: &str, value: Value) -> corlith_core::Result<()> {
    let values = BTreeMap::from([(key.to_owned(), value)]);
    save_settings(ctx, &Actor::testing_operator(), None, &shop(), &values).await
}

/// What the plugin itself would read.
async fn read(ctx: &AppContext, key: &str) -> Option<Value> {
    KernelHost::new(ctx.entities.clone(), ctx.config.clone(), ctx.kv.clone())
        .config_get(&shop(), key)
        .await
        .expect("reads")
}

fn documents(all: &BTreeMap<String, Value>) -> Documents {
    let dir = tempfile::tempdir().expect("dir");
    config_transfer::write_dir(dir.path(), all).expect("written");
    Documents::from_dir(dir.path()).expect("documents")
}

#[corlith_db::test]
async fn a_secret_setting_is_sealed_at_rest_and_read_only_by_its_plugin(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    save(ctx, "api_key", json!("sk-1234")).await.expect("saves");
    save(ctx, "api_key_name", json!("live"))
        .await
        .expect("saves");

    let stored = ctx.config.get(API_KEY).await.expect("reads").expect("set");
    assert!(!stored.to_string().contains("sk-1234"), "{stored}");
    assert_eq!(read(ctx, "api_key").await, Some(json!("sk-1234")));

    // The page's placeholder keeps it, and the overview never carries it.
    save(ctx, "api_key", json!(REDACTED)).await.expect("keeps");
    assert_eq!(read(ctx, "api_key").await, Some(json!("sk-1234")));
    let overview = ctx.plugins.overview().await.expect("overview");
    let setting = |name: &str| {
        let mut settings = overview[0].settings.iter();
        settings
            .find(|setting| setting.name.as_str() == name)
            .expect("declared")
            .value
            .clone()
    };
    assert_eq!(setting("api_key"), Some(json!(REDACTED)));
    assert_eq!(setting("other_key"), None);
    // A setting whose name merely starts like a secret's stays readable.
    assert_eq!(setting("api_key_name"), Some(json!("live")));

    // Moved to another setting, or written in the clear behind the site's back, it is no value.
    ctx.config
        .set("plugin.shop.other_key", &stored)
        .await
        .expect("copied");
    assert_eq!(read(ctx, "other_key").await, None);

    save(ctx, "api_key", Value::Null).await.expect("clears");
    assert_eq!(read(ctx, "api_key").await, None);
}

#[corlith_db::test]
async fn exports_and_imports_never_carry_a_secret_in_the_clear(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    save(ctx, "api_key", json!("sk-1234")).await.expect("saves");

    // Even the operator's export, which reveals other secrets, holds only the sealed value.
    let mut exported = export_documents(ctx, &operator).await.expect("exports");
    let shown = exported.get(API_KEY).expect("listed").clone();
    assert!(!shown.to_string().contains("sk-1234"), "{shown}");

    // That export imports again here…
    import_config(ctx, &operator, documents(&exported), false)
        .await
        .expect("imports");
    assert_eq!(read(ctx, "api_key").await, Some(json!("sk-1234")));
    // …and a value in the clear, or sealed for another setting, does not.
    for (name, value) in [
        (API_KEY, json!("sk-evil")),
        ("plugin.shop.other_key", shown),
    ] {
        let kept = exported.insert(name.to_owned(), value);
        let refused = import_config(ctx, &operator, documents(&exported), false).await;
        assert!(refused.is_err(), "{name}");
        match kept {
            Some(kept) => exported.insert(name.to_owned(), kept),
            None => exported.remove(name),
        };
    }
    assert_eq!(read(ctx, "api_key").await, Some(json!("sk-1234")));
}

#[corlith_db::test]
async fn resetting_the_key_removes_the_secrets_it_sealed(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    save(ctx, "api_key", json!("sk-1234")).await.expect("saves");
    save(ctx, "api_key_name", json!("live"))
        .await
        .expect("saves");
    let affected = reset_site_key(ctx, &Actor::testing_operator(), SiteKeyName::PluginSecrets)
        .await
        .expect("resets");
    assert_eq!(affected, 1);
    assert_eq!(ctx.config.get(API_KEY).await.expect("reads"), None);
    assert_eq!(read(ctx, "api_key_name").await, Some(json!("live")));
    save(ctx, "api_key", json!("sk-5678")).await.expect("saves");
    assert_eq!(read(ctx, "api_key").await, Some(json!("sk-5678")));
}

/// Until a service exists, it says so; it never pretends to have done something.
#[corlith_db::test]
async fn services_that_are_not_there_yet_are_unavailable(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let host = KernelHost::new(ctx.entities.clone(), ctx.config.clone(), ctx.kv.clone());
    let services = host.services();
    let shop = shop();
    let codes = [
        services.records.get(&shop, "orders", "1").await.err(),
        services.mail_jobs.cancel(&shop, "k").await.err(),
        services
            .data
            .media_get(&shop, "1", corlith_plugin::MediaReach::Seen)
            .await
            .err(),
        services.content.site_info(&shop).await.err(),
        services.visitors.set_site_file(&shop, "x", "x").await.err(),
        services
            .outside
            .picture(&shop, "1", 100, corlith_plugin::MediaReach::Seen)
            .await
            .err(),
    ];
    for error in codes {
        assert_eq!(
            error.expect("refused").code,
            corlith_plugin::codes::UNAVAILABLE
        );
    }
    // A plugin that does not run answers nobody, by any of the ways in.
    let request = PluginRequest {
        method: "POST".into(),
        ..PluginRequest::default()
    };
    let public = ctx.plugins.handle_public_request(&shop, request.clone());
    assert!(matches!(public.await, Err(Error::NotFound(_))));
    let webhook = ctx.plugins.handle_webhook(&shop, request);
    assert!(matches!(webhook.await, Err(Error::NotFound(_))));
    let payload = json!({});
    let job = ctx.plugins.run_job(&shop, "nightly", &payload);
    assert!(matches!(job.await, Err(Error::NotFound(_))));
}
