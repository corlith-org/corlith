//! Configuration that names content by its stable key (docs/ARCHITECTURE.md, "Keys in
//! configuration"): menu links and content pieces resolved as the page is made and only for whoever
//! may view the item, through the caches; the content form's key; exports by key and imports of
//! both; and that no answer tells somebody that an item they may not view has a key.

mod common;

use std::collections::BTreeMap;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_entity::Subtype;
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::config_transfer::{Documents, export_documents};
use corlith_kernel::governance::{Actor, import_config};
use corlith_kernel::tools::{self, Flags, Invoker, OperatorKey};
use corlith_kernel::{App, AppContext, paths};
use corlith_paths::menu::{MAX_MENUS, MenuLink};
use serde_json::{Value, json};
use uuid::Uuid;

const NEW: &str = "/admin/content/content/new/article";
const PIECES: &str = "/admin/placements";
const DO: Flags = Flags {
    dry_run: false,
    confirmed: true,
};

/// Post the content form for a new item of `kind` (`content/article`).
async fn post(client: &mut TestClient, kind: &str, title: &str, extra: Value) -> TestResponse {
    let (entity_type, subtype) = kind.split_once('/').expect("a type");
    let path = format!("/admin/content/{entity_type}/new/{subtype}");
    let mut body = json!({ "title": title, "published": true, "fields": {} });
    if kind == "content/article" {
        body["fields"] = json!({ "body": "Body" });
    }
    if let (Value::Object(body), Value::Object(extra)) = (&mut body, extra) {
        body.extend(extra);
    }
    send(client, Method::POST, &path, body, &path).await
}

/// Make an item with key `key` through the form.
async fn keyed(
    client: &mut TestClient,
    ctx: &AppContext,
    kind: &str,
    key: &str,
    live: bool,
) -> Uuid {
    let title = format!("Item {key}");
    let made = post(
        client,
        kind,
        &title,
        json!({ "key": key, "published": live }),
    )
    .await;
    assert_eq!(made.status.as_u16(), 302, "{}", made.text());
    let (entity_type, _) = kind.split_once('/').expect("a type");
    id_of(ctx, entity_type, &title).await
}

async fn id_of(ctx: &AppContext, entity_type: &str, title: &str) -> Uuid {
    let query = corlith_entity::EntityQuery::new(name(entity_type))
        .title_contains(title)
        .with_context(corlith_kernel::access::plugin_context(&name("tests")));
    let found = ctx.entities.query(&query).await.expect("query").items;
    found.first().expect("it was created").id
}

/// Put item `id` through the form with `extra`.
async fn put(
    client: &mut TestClient,
    ctx: &AppContext,
    id: Uuid,
    extra: Value,
) -> (TestResponse, String) {
    let item = ctx.entities.get_raw(id).await.expect("stored");
    let path = format!("/admin/content/{}/{id}", item.entity_type);
    let mut body = json!({
        "title": item.title, "published": item.status, "fields": item.fields,
        "revision_id": item.revision_id,
    });
    if let (Value::Object(body), Value::Object(extra)) = (&mut body, extra) {
        body.extend(extra);
    }
    let edit = format!("{path}/edit");
    (send(client, Method::PUT, &path, body, &edit).await, edit)
}

/// The form went through: on to the list, not back to the form.
fn assert_saved((response, edit): &(TestResponse, String)) {
    assert_eq!(response.status.as_u16(), 303, "{}", response.text());
    assert_ne!(response.location(), Some(edit.as_str()));
}

async fn tool(ctx: &AppContext, tool: &str, input: Value) -> Value {
    let operator = Invoker::operator(&OperatorKey::testing());
    let ran = tools::run(ctx, &operator, tool, input, DO).await;
    ran.unwrap_or_else(|error| panic!("{tool}: {error:?}"))
        .output
}

fn link(id: &str, kind: &str, target: &str) -> Value {
    json!({ "id": id, "title": "", "target": { "kind": kind, "id": target }, "position": 0,
            "enabled": true, "children": [] })
}

async fn save_main(ctx: &AppContext, links: Value) {
    let links: Vec<MenuLink> = serde_json::from_value(links).expect("links");
    let operator = Actor::testing_operator();
    paths::save_menu(ctx, &operator, "main", "Main", links)
        .await
        .expect("the operator names what is not there yet");
}

/// The page's main menu, as text.
async fn main_menu(client: &mut TestClient) -> String {
    client.get("/").await.page().props["layout"]["menus"]["main"].to_string()
}

/// The page's pieces of the zone "feature", as text.
async fn feature(client: &mut TestClient) -> String {
    client.get("/").await.page().props["layout"]["zones"]["feature"].to_string()
}

fn piece(id: &str, item: &str) -> Value {
    json!({ "id": id, "zone": "feature", "piece": { "kind": "content", "item": item } })
}

async fn site(db: Db) -> (App, TestClient) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("block"), name("promo"), "Promotion"),
        )
        .await
        .expect("subtype");
    let root = login(&app, "root").await;
    (app, root)
}

/// Exploit and freshness: a link by key shows only to whoever may view the item, below the
/// anonymous cache too, and follows the key as it is given, moved and taken away.
#[corlith_db::test]
async fn a_menu_link_by_key_follows_the_item_and_its_visibility(db: Db) {
    let (app, mut root) = site(db).await;
    let ctx = app.context();
    let mut nested = link("about", "item", "key:article/about");
    nested["children"] = json!([{ "id": "under", "title": "Below", "position": 0, "enabled": true,
        "children": [], "target": { "kind": "path", "path": "/below" } }]);
    save_main(ctx, json!([nested])).await;
    let mut anonymous = visitor(&app).await;
    let nothing = main_menu(&mut anonymous).await;
    assert!(!nothing.contains("Below"), "nothing has the key: {nothing}");

    let id = keyed(&mut root, ctx, "content/article", "about", false).await;
    let editors = main_menu(&mut root).await;
    assert!(
        editors.contains("Item about") && editors.contains("Below"),
        "{editors}"
    );
    assert_eq!(
        main_menu(&mut anonymous).await,
        nothing,
        "an unpublished item is the same to a visitor as none"
    );
    let published = put(&mut root, ctx, id, json!({ "published": true })).await;
    assert_saved(&published);
    assert!(main_menu(&mut anonymous).await.contains("Item about"));
    let hidden = put(&mut root, ctx, id, json!({ "published": false })).await;
    assert_saved(&hidden);
    assert_eq!(main_menu(&mut anonymous).await, nothing);
    assert_saved(&put(&mut root, ctx, id, json!({ "published": true })).await);
    assert!(main_menu(&mut anonymous).await.contains("Item about"));
    let input = json!({ "type": "article", "id": id, "key": "moved" });
    tool(ctx, "content.rekey", input).await;
    assert_eq!(main_menu(&mut anonymous).await, nothing, "its key changed");
}

/// The same for a piece in a zone.
#[corlith_db::test]
async fn a_piece_by_key_follows_the_item_and_its_visibility(db: Db) {
    let (app, mut root) = site(db).await;
    let ctx = app.context();
    let auth = corlith_auth::testing::authorized();
    ctx.roles
        .grant(&auth, "anonymous", "block.view_published")
        .await
        .expect("granted");
    let id = keyed(&mut root, ctx, "block/promo", "spring", false).await;
    let body = json!({ "placements": [piece("spring", "key:promo/spring")] });
    let saved = send(&mut root, Method::PUT, PIECES, body, PIECES).await;
    assert_redirect(&saved, 303, PIECES);
    let mut anonymous = visitor(&app).await;
    assert!(!feature(&mut anonymous).await.contains("spring"));
    assert!(feature(&mut root).await.contains("Item spring"));
    assert_saved(&put(&mut root, ctx, id, json!({ "published": true })).await);
    assert!(feature(&mut anonymous).await.contains("Item spring"));
    assert_saved(&put(&mut root, ctx, id, json!({ "published": false })).await);
    assert!(!feature(&mut anonymous).await.contains("spring"));
    // The page of the pieces names it for whoever may see it.
    let listed = page(&mut root, PIECES, "Admin/Placements/Index").await;
    let blocks = listed.props["blocks"].to_string();
    assert!(blocks.contains(r#""id":"key:promo/spring""#), "{blocks}");
}

/// Exploit (oracle): naming the key of an item one may not view is refused, and told, exactly as
/// naming a key no item has: in the menu, in the zones, by the health check and in an export.
#[corlith_db::test]
async fn a_hidden_items_key_is_told_apart_from_none_nowhere(db: Db) {
    let (app, mut root) = site(db).await;
    let ctx = app.context();
    let builder = [
        "admin.access",
        "menus.administer",
        "placements.administer",
        "content.view_published",
        "block.view_published",
        "config.administer",
        "site.status",
    ];
    role(ctx, "builder", &builder).await;
    let ben = user(ctx, "ben", &["builder"]).await;
    let mut ben_client = login(&app, "ben").await;
    let secret = keyed(&mut root, ctx, "content/article", "secret", false).await;
    keyed(&mut root, ctx, "content/article", "open", true).await;
    keyed(&mut root, ctx, "block/promo", "secret", false).await;
    // Published, and hidden from everybody but administrators by a package's handler: the lists
    // do not ask it, a page of the item does.
    keyed(&mut root, ctx, "content/article", "handled", true).await;
    keyed(&mut root, ctx, "block/promo", "handled", true).await;
    for hook in ["entity.content.article.access", "entity.block.promo.access"] {
        let hide = handler_fn(|payload: Value| async move {
            let hidden = payload["operation"] == json!("view")
                && payload["principal_class"] != json!("administrator")
                && payload["entity"]["title"] == json!("Item handled");
            Ok(if hidden {
                json!({ "allowed": false })
            } else {
                payload
            })
        });
        ctx.hooks.register(hook, "probe", 0, hide);
    }
    let menu = "/admin/menus/main";
    let mut answers = Vec::new();
    for key in ["secret", "handled", "absent"] {
        let body =
            json!({ "label": "Main", "links": [link("a", "item", &format!("key:article/{key}"))] });
        let refused = send(&mut ben_client, Method::PUT, menu, body, menu).await;
        let errors = errors_after(&mut ben_client, &refused, menu).await;
        assert!(errors["links.a"].is_string(), "{errors}");
        let body = json!({ "placements": [piece("p", &format!("key:promo/{key}"))] });
        let refused = send(&mut ben_client, Method::PUT, PIECES, body, PIECES).await;
        let pieces = errors_after(&mut ben_client, &refused, PIECES).await;
        assert!(pieces["placements.p.item"].is_string(), "{pieces}");
        // Stored by somebody else: shown to him as nothing, and he may save the rest of the menu.
        save_main(
            ctx,
            json!([link("a", "item", &format!("key:article/{key}"))]),
        )
        .await;
        let form = page(&mut ben_client, menu, "Admin/Menus/Form").await;
        assert_eq!(form.props["items"], json!({}));
        let kept = json!({ "label": "Main", "links": [link("a", "item", &format!("key:article/{key}")),
            link("b", "item", "key:article/open")] });
        let saved = send(&mut ben_client, Method::PUT, menu, kept, menu).await;
        assert_redirect(&saved, 303, menu);
        let form = page(&mut ben_client, menu, "Admin/Menus/Form").await;
        assert_eq!(
            form.props["items"]["content/key:article/open"]["title"],
            json!("Item open")
        );
        // What an account's tool says of the site's health.
        let caller = ctx.access.principal_for(Some(ben.id)).await.expect("ben");
        let invoker = Invoker::of(caller, Actor::user(ben.id), corlith_tools::Front::Api);
        let ran = tools::run(ctx, &invoker, "site.doctor", json!({}), DO).await;
        let checks = ran.expect("examined").output["checks"].clone();
        let keys = checks.as_array().expect("checks").iter();
        let keys: Vec<&Value> = keys.filter(|check| check["check"] == "keys").collect();
        assert_eq!(keys[0]["outcome"], json!("warning"), "{keys:?}");
        let said = format!("{errors}{pieces}{keys:?}");
        answers.push(said.replace(key, "KEY"));
    }
    assert_eq!(answers[0], answers[2]);
    assert_eq!(answers[1], answers[2]);

    // Stored by its id, a hidden item is exported by it: that it has a key is not said.
    let open = id_of(ctx, "content", "Item open").await;
    let both = json!([
        link("a", "item", &secret.to_string()),
        link("b", "item", &open.to_string())
    ]);
    save_main(ctx, both).await;
    let export = export_documents(ctx, &Actor::user(ben.id))
        .await
        .expect("exported");
    let links = &export["menu.main"]["links"];
    assert_eq!(links[0]["target"]["id"], json!(secret.to_string()));
    assert_eq!(links[1]["target"]["id"], json!("key:article/open"));
}

/// The content form shows the key, gives a first one to whoever may, and says of a key that is
/// not free whose it is only to whoever may view that item.
#[corlith_db::test]
async fn the_content_form_gives_a_first_key(db: Db) {
    let (app, mut root) = site(db).await;
    let ctx = app.context();
    let writer = [
        "admin.access",
        "content.article.create",
        "content.article.edit_any",
        "content.view_published",
    ];
    role(ctx, "writer", &writer).await;
    // Whoever may edit every article may view every one: she may edit her own only.
    let namer = [
        "admin.access",
        "content.article.create",
        "content.article.edit_own",
        "content.view_published",
        "content.set_keys",
    ];
    role(ctx, "namer", &namer).await;
    user(ctx, "wanda", &["writer"]).await;
    user(ctx, "nora", &["namer"]).await;
    let id = keyed(&mut root, ctx, "content/article", "about", true).await;
    let edit = format!("/admin/content/content/{id}/edit");
    let form = page(&mut root, &edit, "Admin/Content/Form").await;
    assert_eq!(
        form.props["item_key"],
        json!({ "value": "about", "may_set": false })
    );
    let revisions = ctx.entities.revisions(id).await.expect("revisions");
    assert!(revisions[0].log.contains("about"), "{}", revisions[0].log);

    // Without the permission: not offered, and refused with nothing made.
    let mut wanda = login(&app, "wanda").await;
    let form = page(&mut wanda, NEW, "Admin/Content/Form").await;
    assert_eq!(
        form.props["item_key"],
        json!({ "value": null, "may_set": false })
    );
    let refused = post(
        &mut wanda,
        "content/article",
        "Sneaky",
        json!({ "key": "mine" }),
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let sneaky = corlith_entity::EntityQuery::new(name("content"))
        .title_contains("Sneaky")
        .with_context(corlith_kernel::access::plugin_context(&name("tests")));
    let made = ctx.entities.query(&sneaky).await.expect("query");
    assert!(made.items.is_empty());
    let plain = post(
        &mut wanda,
        "content/article",
        "Plain",
        json!({ "key": " " }),
    )
    .await;
    assert_eq!(plain.status.as_u16(), 302, "{}", plain.text());
    let plain = id_of(ctx, "content", "Plain").await;
    let (refused, _) = put(&mut wanda, ctx, plain, json!({ "key": "mine" })).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    // The key an item has comes back with its form unchanged, whoever saves it.
    let same = put(&mut wanda, ctx, id, json!({ "key": "about" })).await;
    assert_saved(&same);

    let mut nora = login(&app, "nora").await;
    let form = page(&mut nora, NEW, "Admin/Content/Form").await;
    assert_eq!(
        form.props["item_key"],
        json!({ "value": null, "may_set": true })
    );
    keyed(&mut root, ctx, "content/article", "hidden", false).await;
    let gone = keyed(&mut root, ctx, "content/article", "gone", true).await;
    let input = json!({ "type": "article", "id": gone });
    tool(ctx, "content.delete", input).await;
    let mut refusals = Vec::new();
    for key in ["about", "hidden", "gone", "Not A Key"] {
        let refused = post(&mut nora, "content/article", "Other", json!({ "key": key })).await;
        let errors = errors_after(&mut nora, &refused, NEW).await;
        refusals.push(errors["key"].as_str().expect("refused").to_owned());
    }
    assert!(
        refusals[0].contains("Item about"),
        "she may view it: {refusals:?}"
    );
    assert_eq!(
        refusals[1], refusals[2],
        "a hidden item's key and a retired one"
    );
    assert!(!refusals[1].contains("Item"), "{refusals:?}");
    assert_ne!(refusals[3], refusals[1]);

    // An item without one gets its first; another one is not the form's to give.
    let hers = post(&mut nora, "content/article", "Hers", json!({})).await;
    assert_eq!(hers.status.as_u16(), 302, "{}", hers.text());
    let plain = id_of(ctx, "content", "Hers").await;
    let given = put(&mut nora, ctx, plain, json!({ "key": "plain" })).await;
    assert_saved(&given);
    let shown = tool(
        ctx,
        "content.show",
        json!({ "type": "article", "id": "key:plain" }),
    )
    .await;
    assert_eq!(shown["id"], json!(plain));
    let (refused, edit) = put(&mut nora, ctx, plain, json!({ "key": "other" })).await;
    let errors = errors_after(&mut nora, &refused, &edit).await;
    assert!(errors["key"].is_string(), "{errors}");

    // A translation has none of its own: neither when it is made nor later.
    let mut languages = ctx.languages.settings().await.expect("languages");
    languages.languages.push(
        serde_json::from_value(
            json!({ "code": "fr", "name": "Français", "direction": "ltr",
            "prefix": "fr", "enabled": true }),
        )
        .expect("a language"),
    );
    corlith_kernel::language::save_settings(ctx, &Actor::testing_operator(), languages)
        .await
        .expect("languages");
    let french = format!("/admin/content/content/{id}/translations/fr");
    let new = format!("{french}/new");
    let form = page(&mut root, &new, "Admin/Content/Form").await;
    assert_eq!(form.props["item_key"], Value::Null);
    let body = |key: &str| json!({ "title": "A propos", "published": true, "fields": { "body": "Corps" }, "key": key });
    let refused = send(&mut root, Method::POST, &french, body("a_propos"), &new).await;
    let errors = errors_after(&mut root, &refused, &new).await;
    assert!(errors["key"].is_string(), "{errors}");
    let made = send(&mut root, Method::POST, &french, body(""), &new).await;
    assert!(made.status.is_redirection() && made.location() != Some(new.as_str()));
    let original = ctx.entities.get_raw(id).await.expect("stored");
    let translated = corlith_kernel::language::translation::translations_of(ctx, &original)
        .await
        .expect("translations")[0]
        .id;
    let (refused, edit) = put(&mut root, ctx, translated, json!({ "key": "a_propos" })).await;
    let errors = errors_after(&mut root, &refused, &edit).await;
    assert!(errors["key"].is_string(), "{errors}");
}

/// An export names content by its key, the same documents import on a site where the items have
/// other ids, an import by id works as before, and an export compared with its site is no change.
#[corlith_db::test]
async fn an_export_names_content_by_key_and_an_import_takes_both(db: Db) {
    let (app, mut root) = site(db).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    let about = keyed(&mut root, ctx, "content/article", "about", true).await;
    let promo = keyed(&mut root, ctx, "block/promo", "spring", true).await;
    let plain = article(ctx, "No key", true, None).await.id;
    let two = json!([
        link("a", "item", &about.to_string()),
        link("b", "item", &plain.to_string())
    ]);
    save_main(ctx, two).await;
    let body = json!({ "placements": [piece("p", &promo.to_string())] });
    let saved = send(&mut root, Method::PUT, PIECES, body, PIECES).await;
    assert_redirect(&saved, 303, PIECES);
    let mut home = serde_json::to_value(ctx.site().await.expect("site")).expect("json");
    home["home_page"] = json!(format!("item:{about}"));
    ctx.config
        .set("system.site", &home)
        .await
        .expect("home page");

    let exported = export_documents(ctx, &operator).await.expect("exported");
    let links = &exported["menu.main"]["links"];
    assert_eq!(links[0]["target"]["id"], json!("key:article/about"));
    assert_eq!(links[1]["target"]["id"], json!(plain.to_string()));
    let placed = &exported["theme.placements"]["placements"][0]["piece"]["item"];
    assert_eq!(placed, &json!("key:promo/spring"));
    assert_eq!(
        exported["system.site"]["home_page"],
        json!("key:article/about")
    );

    let documents = Documents::from_values(exported.clone()).expect("documents");
    import_config(ctx, &operator, documents, false)
        .await
        .expect("imported");
    let stored = ctx
        .config
        .get("menu.main")
        .await
        .expect("read")
        .expect("stored");
    assert_eq!(
        stored["links"][0]["target"]["id"],
        json!("key:article/about")
    );
    assert!(
        main_menu(&mut visitor(&app).await)
            .await
            .contains("Item about")
    );
    assert_eq!(
        export_documents(ctx, &operator).await.expect("again"),
        exported
    );
    let mut by_id = exported.clone();
    by_id.insert("menu.main".into(), {
        let mut menu = exported["menu.main"].clone();
        menu["links"][0]["target"]["id"] = json!(about.to_string());
        menu
    });
    let documents = Documents::from_values(by_id).expect("documents");
    import_config(ctx, &operator, documents, false)
        .await
        .expect("imported");
    let stored = ctx
        .config
        .get("menu.main")
        .await
        .expect("read")
        .expect("stored");
    assert_eq!(stored["links"][0]["target"]["id"], json!(about.to_string()));
}

/// An import stores menus and path documents as the forms do, and makes no more menus than they.
#[corlith_db::test]
async fn an_import_normalises_menus_and_paths(db: Db) {
    let (app, _root) = site(db).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    let mut all: BTreeMap<String, Value> = export_documents(ctx, &operator).await.expect("export");
    let untidy = |id: &str, position: u32| {
        json!({ "id": id, "title": "  Our \u{202e} team ", "position": position, "enabled": true,
                "children": [], "target": { "kind": "path", "path": "/Team/" } })
    };
    all.insert(
        "menu.main".into(),
        json!({ "name": "main", "label": "  Main ", "links": [untidy("b", 2), untidy("a", 1)] }),
    );
    all.insert(
        "paths.pattern.content.article".into(),
        json!({ "entity_type": "content", "subtype": "article", "alias": "  posts/{title} ", "title": " {title} ", "description": "" }),
    );
    let documents = Documents::from_values(all.clone()).expect("documents");
    import_config(ctx, &operator, documents, false)
        .await
        .expect("imported");
    let stored = ctx.paths.menu("main").await.expect("menu");
    assert_eq!(
        stored.clone().normalised().expect("valid"),
        stored,
        "as the editor saves it"
    );
    assert_eq!(stored.label, "Main");
    let ids: Vec<&str> = stored.links.iter().map(|link| link.id.as_str()).collect();
    assert_eq!(ids, ["a", "b"], "in order");
    let pattern = ctx
        .config
        .get("paths.pattern.content.article")
        .await
        .expect("read");
    let pattern = pattern.expect("stored");
    assert_eq!(pattern["alias"], json!("posts/{title}"));
    assert_eq!(pattern["title"], json!("{title}"));

    let menus =
        |all: &BTreeMap<String, Value>| all.keys().filter(|name| name.starts_with("menu.")).count();
    let add = |all: &mut BTreeMap<String, Value>, number: usize| {
        let name = format!("extra_{number}");
        let menu = json!({ "name": name, "label": "Extra", "links": [] });
        all.insert(format!("menu.{name}"), menu);
    };
    let mut full = all.clone();
    let mut number = 0;
    while menus(&full) < MAX_MENUS {
        add(&mut full, number);
        number += 1;
    }
    let mut over = full.clone();
    add(&mut over, number);
    let documents = Documents::from_values(over).expect("documents");
    let refused = import_config(ctx, &operator, documents, false).await;
    assert!(refused.is_err(), "one more than the editor makes");
    let documents = Documents::from_values(full).expect("documents");
    import_config(ctx, &operator, documents, false)
        .await
        .expect("as many as it makes");
}

/// A content type's new name reaches the keys of its items and what names them by one.
#[corlith_db::test]
async fn a_renamed_type_keeps_its_items_keys(db: Db) {
    let (app, mut root) = site(db).await;
    let ctx = app.context();
    let id = keyed(&mut root, ctx, "content/article", "about", true).await;
    save_main(ctx, json!([link("a", "item", "key:article/about")])).await;
    keyed(&mut root, ctx, "block/promo", "spring", true).await;
    let body = json!({ "placements": [piece("p", "key:promo/spring")] });
    let saved = send(&mut root, Method::PUT, PIECES, body, PIECES).await;
    assert_redirect(&saved, 303, PIECES);
    for (entity_type, from, to) in [("content", "article", "post"), ("block", "promo", "offer")] {
        corlith_kernel::subtype_rename::rename_subtype(
            ctx,
            &Actor::testing_operator(),
            &name(entity_type),
            &name(from),
            name(to),
        )
        .await
        .expect("renamed");
    }
    let shown = tool(
        ctx,
        "content.show",
        json!({ "type": "post", "id": "key:about" }),
    )
    .await;
    assert_eq!(shown["id"], json!(id));
    assert!(
        main_menu(&mut visitor(&app).await)
            .await
            .contains("Item about")
    );
    assert!(feature(&mut root).await.contains("Item spring"));
    let stored = ctx
        .config
        .get("menu.main")
        .await
        .expect("read")
        .expect("stored");
    assert_eq!(stored["links"][0]["target"]["id"], json!("key:post/about"));
}

/// Eightieth review BU6: a rename onto the name of a former type may give that type's retired key to
/// another item, which whatever still names the key then names. The rename's record says so.
#[corlith_db::test]
async fn a_rename_records_the_retired_keys_it_frees(db: Db) {
    let (app, mut root) = site(db).await;
    let ctx = app.context();
    let rename = async |from: &str, to: &str| {
        let actor = Actor::testing_operator();
        let (content, from, to) = (name("content"), name(from), name(to));
        corlith_kernel::subtype_rename::rename_subtype(ctx, &actor, &content, &from, to)
            .await
            .expect("renamed");
        let query = corlith_kernel::governance::AuditQuery {
            action: Some("subtype.rename".to_owned()),
            limit: 1,
            ..Default::default()
        };
        let page = corlith_kernel::governance::audit_log(ctx, &query)
            .await
            .expect("read");
        page.entries[0].summary["freed_keys"].clone()
    };
    let former = keyed(&mut root, ctx, "content/article", "about", true).await;
    keyed(&mut root, ctx, "content/page", "about", true).await;
    assert_eq!(rename("page", "leaf").await, json!([]));
    ctx.entities
        .delete(former)
        .await
        .expect("deleted, its key retired");
    ctx.subtypes
        .delete(&name("content"), &name("article"))
        .await
        .expect("the type is gone");
    assert_eq!(
        rename("leaf", "article").await,
        json!([{ "key": "about", "former_item": former }])
    );
}

/// The content form finds the link it gave an item in a menu brought from another site, where the
/// item had another id, and the link goes on naming the item by its key.
#[corlith_db::test]
async fn the_form_keeps_its_link_by_key(db: Db) {
    let (app, mut root) = site(db).await;
    let ctx = app.context();
    let id = keyed(&mut root, ctx, "content/article", "about", true).await;
    let foreign = format!("i{}", "0123456789abcdef0123456789abcde");
    save_main(
        ctx,
        json!([
            link(&foreign, "item", "key:article/about"),
            link("own", "item", "key:article/about")
        ]),
    )
    .await;
    let edit = format!("/admin/content/content/{id}/edit");
    let form = page(&mut root, &edit, "Admin/Content/Form").await;
    assert_eq!(
        form.props["menu_link"]["menu"],
        json!("main"),
        "{:?}",
        form.props["menu_link"]
    );
    let menu = json!({ "menu": { "menu": "main", "parent": null, "title": "About" } });
    let saved = put(&mut root, ctx, id, menu).await;
    assert_saved(&saved);
    let stored = ctx
        .config
        .get("menu.main")
        .await
        .expect("read")
        .expect("stored");
    let links = stored["links"].as_array().expect("links");
    assert_eq!(links.len(), 2, "its link is moved, not added: {links:?}");
    for link in links {
        assert_eq!(link["target"]["id"], json!("key:article/about"));
    }
}

/// An export names the terms a listing's criteria compare with by their key — one the exporter may
/// not view stays the id the listing holds —, an import takes both, and a renamed term set takes
/// the keys that name its terms with it.
#[corlith_db::test]
async fn a_listing_names_its_terms_by_key_in_an_export(db: Db) {
    let (app, _root) = site(db).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    corlith_kernel::terms::create_set(ctx, &operator, name("topics"), "Topics", "")
        .await
        .expect("a set");
    ctx.entity_access
        .create_subtype(
            &operator,
            Subtype::new(name("content"), name("story"), "Story")
                .with_field(
                    corlith_entity::FieldDefinition::new(
                        name("topic"),
                        "Topic",
                        name("entity_reference"),
                    )
                    .settings(json!({ "target_type": "term", "target_subtypes": ["topics"] })),
                )
                .with_field(corlith_entity::FieldDefinition::new(
                    name("code"),
                    "Code",
                    name("text"),
                )),
        )
        .await
        .expect("a type");
    let mut ids = Vec::new();
    for (key, live) in [("rust", true), ("secret", false)] {
        let input = json!({ "type": "topics", "title": key, "key": key });
        let made = tool(ctx, "term.create", input).await;
        let id = Uuid::try_parse(made["id"].as_str().expect("an id")).expect("a uuid");
        let stored = ctx.entities.get_raw(id).await.expect("stored");
        ctx.entity_access
            .update(
                Invoker::operator(&OperatorKey::testing()).principal(),
                id,
                stored.revision_id,
                corlith_kernel::EntityEdit {
                    title: key.to_owned(),
                    published: live,
                    fields: serde_json::Map::new(),
                },
            )
            .await
            .expect("saved");
        ids.push(id.to_string());
    }
    let listing = json!({
        "name": "news", "label": "News", "entity_type": "content", "subtypes": ["story"],
        "criteria": { "items": [
            { "kind": "condition", "on": "field", "field": "topic", "op": "in", "value": ids },
            { "kind": "group", "match": "any", "items": [
                { "kind": "condition", "on": "field", "field": "topic", "op": "ne", "value": ids[0] },
                { "kind": "condition", "on": "field", "field": "code", "op": "eq", "value": ids[0] }
            ] }
        ] }
    });
    let listing = serde_json::from_value(listing).expect("a listing");
    corlith_kernel::listings::save(ctx, &operator, listing, true)
        .await
        .expect("saved");
    let compared = |data: &Value| {
        let items = &data["criteria"]["items"];
        json!([
            items[0]["value"],
            items[1]["items"][0]["value"],
            items[1]["items"][1]["value"]
        ])
    };
    let all = export_documents(ctx, &operator).await.expect("exported");
    assert_eq!(
        compared(&all["listing.news"]),
        json!([
            ["key:topics/rust", "key:topics/secret"],
            "key:topics/rust",
            ids[0]
        ]),
        "a text that only looks like an id is left"
    );
    let builder = [
        "admin.access",
        "listings.administer",
        "config.administer",
        "content.view_published",
        "term.view_published",
    ];
    role(ctx, "builder", &builder).await;
    let ben = user(ctx, "ben", &["builder"]).await;
    let his = export_documents(ctx, &Actor::user(ben.id))
        .await
        .expect("exported");
    assert_eq!(
        compared(&his["listing.news"])[0],
        json!(["key:topics/rust", ids[1]]),
        "that the hidden term has a key is not said"
    );
    // Taken in as it went out, and stored as it was given.
    import_config(
        ctx,
        &operator,
        Documents::from_values(all.clone()).expect("documents"),
        false,
    )
    .await
    .expect("imported");
    let stored = async || {
        let document = ctx.config.get("listing.news").await.expect("read");
        compared(&document.expect("there"))
    };
    assert_eq!(stored().await, compared(&all["listing.news"]));
    let (terms, topics) = (name("term"), name("topics"));
    corlith_kernel::subtype_rename::rename_subtype(
        ctx,
        &operator,
        &terms,
        &topics,
        name("subjects"),
    )
    .await
    .expect("renamed");
    assert_eq!(
        stored().await[0],
        json!(["key:subjects/rust", "key:subjects/secret"])
    );
}
