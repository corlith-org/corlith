//! The `clerk` guest (`examples/plugins/clerk`), installed under one id or several, and told
//! what to do with the services of interface 0.3.
#![allow(dead_code)]

use std::collections::BTreeSet;

use corlith_core::Identifier;
use corlith_db::Db;
use corlith_kernel::governance::Actor;
use corlith_kernel::governance::plugins::{enable, install, uninstall};
use corlith_kernel::{App, AppBuilder, AppContext};
use corlith_plugin::testing::{example_guest, examples_dir};
use corlith_plugin::{Package, PluginPrincipal, PluginRequest};
use serde_json::Value;

pub fn id(name: &str) -> Identifier {
    Identifier::new(name).expect("id")
}

pub async fn app(db: Db) -> App {
    app_with(db, |builder| builder).await
}

pub async fn app_with(db: Db, adjust: impl FnOnce(AppBuilder) -> AppBuilder) -> App {
    let builder = AppBuilder::testing(db).settings(|settings| {
        settings.plugins.allow_unsigned = true;
        // Debug builds on a busy machine.
        settings.plugins.call_timeout_ms = 60_000;
    });
    adjust(builder).build().await.expect("builds")
}

/// The clerk's package as plugin `name`, `extra` in place of nothing in its manifest.
pub fn package(name: &str, version: &str, adjust: impl Fn(String) -> String) -> Vec<u8> {
    package_of("clerk", name, version, adjust)
}

/// [`package`], of another example `guest`.
pub fn package_of(
    guest: &str,
    name: &str,
    version: &str,
    adjust: impl Fn(String) -> String,
) -> Vec<u8> {
    let manifest = std::fs::read_to_string(examples_dir().join(guest).join("plugin.toml"))
        .expect("manifest")
        .replace(&format!("id = \"{guest}\""), &format!("id = \"{name}\""))
        .replace(&format!("plugin.{guest}."), &format!("plugin.{name}."))
        // Its own hooks.
        .replace(&format!("name = \"{guest}."), &format!("name = \"{name}."))
        .replace("version = \"1.0.0\"", &format!("version = \"{version}\""));
    let wasm = example_guest(guest).unwrap_or_else(|error| panic!("{error}"));
    Package::new(adjust(manifest).into_bytes(), wasm)
        .expect("a package")
        .to_archive()
        .expect("packs")
}

/// Install the clerk as `name` and let it have everything it asks for.
pub async fn hire(ctx: &AppContext, name: &str) {
    install_and_enable(ctx, name, &package(name, "1.0.0", |manifest| manifest)).await;
}

pub async fn install_and_enable(ctx: &AppContext, name: &str, package: &[u8]) {
    let operator = Actor::testing_operator();
    let installed = install(ctx, &operator, package).await.expect("installs");
    let granted: BTreeSet<_> = installed.manifest.capabilities.iter().cloned().collect();
    enable(
        ctx,
        &operator,
        None,
        &id(name),
        granted,
        &installed.consent_sha256,
        &[],
    )
    .await
    .expect("enables");
}

/// Uninstall plugin `name`.
pub async fn remove(ctx: &AppContext, name: &str) {
    uninstall(ctx, &Actor::testing_operator(), None, &id(name), None)
        .await
        .expect("uninstalls");
}

/// Await all at once.
pub async fn together<F: Future>(all: impl Iterator<Item = F>) -> Vec<F::Output> {
    let mut waiting: Vec<_> = all.map(|one| (Box::pin(one), None)).collect();
    std::future::poll_fn(|cx| {
        let mut open = false;
        for (one, done) in &mut waiting {
            if done.is_none() {
                match one.as_mut().poll(cx) {
                    std::task::Poll::Ready(output) => *done = Some(output),
                    std::task::Poll::Pending => open = true,
                }
            }
        }
        if open {
            std::task::Poll::Pending
        } else {
            std::task::Poll::Ready(())
        }
    })
    .await;
    waiting
        .into_iter()
        .map(|(_, done)| done.expect("finished"))
        .collect()
}

/// Tell plugin `name` what to do; what it answered.
pub async fn tell(ctx: &AppContext, name: &str, call: Value) -> Value {
    let request = PluginRequest {
        method: "POST".into(),
        path: "call".into(),
        body: call.to_string().into_bytes(),
        principal: PluginPrincipal {
            user_id: None,
            permissions: BTreeSet::from([format!("plugin.{name}.call")]),
        },
        ..PluginRequest::default()
    };
    let response = ctx
        .plugins
        .handle_request(&id(name), request)
        .await
        .expect("answers");
    serde_json::from_slice(&response.body).expect("JSON")
}

/// [`tell`], for a call that must succeed.
pub async fn done(ctx: &AppContext, name: &str, call: Value) -> Value {
    let mut answer = tell(ctx, name, call.clone()).await;
    assert!(answer.get("error").is_none(), "{call}: {answer}");
    answer["ok"].take()
}

/// [`tell`], for a call that must be refused; the code it was refused with.
pub async fn refused(ctx: &AppContext, name: &str, call: Value) -> String {
    let answer = tell(ctx, name, call.clone()).await;
    answer["error"]
        .as_str()
        .unwrap_or_else(|| panic!("{call} was not refused: {answer}"))
        .to_owned()
}
