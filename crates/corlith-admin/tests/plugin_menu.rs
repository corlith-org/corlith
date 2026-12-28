//! The plugins' own pages in the administration's menu.

mod common;

use std::collections::BTreeSet;

use common::*;
use corlith_db::Db;
use corlith_http::testing::TestClient;
use corlith_kernel::AppContext;
use corlith_kernel::governance::{Actor, change_grants, plugins};
use corlith_plugin::Package;
use corlith_plugin::testing::example_guest;
use serde_json::{Value, json};

/// The hello guest as the package `id`, called `label`; it runs.
async fn install(ctx: &AppContext, id: &str, label: &str, extra: &str) {
    let manifest = format!(
        "id = \"{id}\"\nname = \"{label}\"\nversion = \"1.0.0\"\napi_version = \"0.3\"\n\
         capabilities = [\"log\", \"kv\"]\n{extra}\n\
         [[permissions]]\nid = \"plugin.{id}.view\"\ntitle = \"See it\"\n\
         [[routes]]\nmethod = \"GET\"\npath = \"\"\npermission = \"plugin.{id}.view\"\n\
         [[routes]]\nmethod = \"GET\"\npath = \"list\"\ntitle = \"Greetings\"\n\
         permission = \"plugin.{id}.view\"\n"
    );
    let wasm = example_guest("hello").unwrap_or_else(|error| panic!("{error}"));
    let package = Package::new(manifest.into_bytes(), wasm).expect("a package");
    let (operator, id) = (Actor::testing_operator(), name(id));
    plugins::install(ctx, &operator, &package.to_archive().expect("packs"))
        .await
        .expect("installs");
    enable(ctx, id.as_str()).await;
}

async fn enable(ctx: &AppContext, id: &str) {
    let (operator, id) = (Actor::testing_operator(), name(id));
    let review = ctx.plugins.review(&id).await.expect("a review");
    let granted: BTreeSet<_> = ["log", "kv"]
        .iter()
        .map(|capability| capability.parse().expect("a capability"))
        .collect();
    plugins::enable(
        ctx,
        &operator,
        None,
        &id,
        granted,
        &review.consent_sha256,
        &[],
    )
    .await
    .expect("runs");
}

/// The menu of a page of the administration.
async fn menu(client: &mut TestClient) -> Vec<Value> {
    let shown = page(client, "/admin", "Admin/Dashboard").await;
    shown.props["menu"].as_array().expect("a menu").clone()
}

fn plugins_in(menu: &[Value]) -> Vec<(&str, &str)> {
    let group = menu.iter().find(|item| item["group"] == "plugins");
    let children = group.and_then(|group| group["children"].as_array());
    children
        .into_iter()
        .flatten()
        .map(|item| {
            let text = |key: &str| item[key].as_str().expect("a text");
            (text("label"), text("href"))
        })
        .collect()
}

#[corlith_db::test]
async fn the_menu_leads_to_the_plugins_one_may_open_and_changes_at_once(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|settings| settings.plugins.allow_unsigned = true)
    })
    .await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "clerk", &["admin.access"]).await;
    user(ctx, "carla", &["clerk"]).await;
    let mut root = login(&app, "root").await;
    let mut carla = login(&app, "carla").await;
    assert!(plugins_in(&menu(&mut root).await).is_empty(), "no heading");

    install(ctx, "polls", "Polls", "").await;
    install(ctx, "greeter", "Greeter", "main_page = \"list\"").await;
    install(ctx, "trap", "Sign-in security", "").await;
    let seen = menu(&mut root).await;
    assert_eq!(
        plugins_in(&seen),
        [
            ("Greetings (greeter)", "/plugins/greeter/list"),
            ("Polls", "/plugins/polls/"),
            ("Sign-in security (trap)", "/plugins/trap/"),
        ]
    );
    let labels: Vec<&str> = seen
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    let at = labels
        .iter()
        .position(|label| *label == "From your plugins");
    let at = at.expect("the heading");
    assert_eq!((labels[at - 1], labels[at + 1]), ("Content", "Structure"));

    // Whoever may open none sees no heading; a role that changes counts at once.
    assert!(plugins_in(&menu(&mut carla).await).is_empty());
    let polls = ["plugin.polls.view".to_owned()];
    let operator = Actor::testing_operator();
    change_grants(ctx, &operator, "clerk", &polls, &[], false)
        .await
        .expect("granted");
    let now = menu(&mut carla).await;
    assert_eq!(plugins_in(&now), [("Polls", "/plugins/polls/")]);
    let opened = carla.inertia_get("/plugins/polls/").await;
    assert_eq!(opened.status.as_u16(), 200, "what the menu shows opens");
    let hidden = carla.inertia_get("/plugins/trap/").await;
    assert_eq!(hidden.status.as_u16(), 403, "what it does not does not");
    assert_eq!(
        opened.page().props["menu"],
        json!(now),
        "also on a plugin's own page"
    );

    plugins::disable(ctx, &operator, None, &name("polls"), None)
        .await
        .expect("stopped");
    assert!(plugins_in(&menu(&mut carla).await).is_empty());
    enable(ctx, "polls").await;
    assert_eq!(plugins_in(&menu(&mut carla).await).len(), 1);

    // The site's own pages carry none of it.
    let front = root.inertia_get("/").await.page().props["menu"].to_string();
    assert!(!front.contains("/plugins/"), "{front}");
}

/// The name of a plugin alone could be the id of another that is installed, whether that one runs or
/// not (eighty-third review BX4): then the id stands beside it.
#[corlith_db::test]
async fn a_name_that_could_be_another_installed_plugins_id_has_the_id_beside_it(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|settings| settings.plugins.allow_unsigned = true)
    })
    .await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    install(ctx, "web_polls", "Web polls", "").await;
    assert_eq!(
        plugins_in(&menu(&mut root).await),
        [("Web polls", "/plugins/web_polls/")]
    );
    install(ctx, "webpolls", "Questions", "").await;
    let operator = Actor::testing_operator();
    plugins::disable(ctx, &operator, None, &name("webpolls"), None)
        .await
        .expect("stopped");
    assert_eq!(
        plugins_in(&menu(&mut root).await),
        [("Web polls (web_polls)", "/plugins/web_polls/")]
    );
}
