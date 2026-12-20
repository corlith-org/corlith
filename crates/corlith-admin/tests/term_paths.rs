//! Term pages as routed pages, through HTTP, on every backend: aliases and alias patterns of
//! term sets (with their parents), redirects when a term moves, the sitemap, menu links to
//! terms, the web API, and the attacks each guard exists for (docs/AGENTS.md rule 11, written
//! before the guards): a hidden term is not found through any door, terms and items share one
//! namespace of paths, a hidden field or parent never names a public address, a limited editor
//! of one term set changes no other address, and a menu never links what its editor may not
//! view.

mod common;

use std::time::Duration;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_entity::{Entity, EntityData, NewEntity, RevisionMeta};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::AppContext;
use corlith_kernel::governance::Actor;
use corlith_kernel::paths;
use corlith_kernel::terms::PARENT_FIELD;
use corlith_paths::menu::{LinkTarget, MenuLink};
use serde_json::{Value, json};
use uuid::Uuid;

/// A site with the web API turned on (its answers are compared with an unknown path's).
async fn site(db: Db) -> corlith_kernel::App {
    app_with(db, |builder| {
        builder
            .settings(|settings| settings.api.enabled = true)
            .jobs_workers(true)
            .worker_config(|config| {
                config.poll_interval = Duration::from_millis(50);
            })
    })
    .await
}

/// Create the `topics` term set, and wait until what follows its creation (a gate change) is
/// carried out: carried out after a test gives the set a pattern naming the parents, it would
/// queue the set's follow job then, which the test does not expect.
async fn topics(ctx: &AppContext) {
    corlith_kernel::terms::create_set(
        ctx,
        &Actor::testing_operator(),
        name("topics"),
        "Topics",
        "",
    )
    .await
    .expect("set");
    until("the set's follow-up was carried out", || async {
        waiting_follow_ups(ctx).await == 0
    })
    .await;
}

async fn term(ctx: &AppContext, title: &str, published: bool, parent: Option<&Entity>) -> Entity {
    let mut data = EntityData::new(title).published(published);
    if let Some(parent) = parent {
        data.fields
            .insert(PARENT_FIELD.to_owned(), json!(parent.id.to_string()));
    }
    ctx.entities
        .create(
            NewEntity::new(name("term"), name("topics"), data),
            RevisionMeta::default(),
        )
        .await
        .expect("term")
}

async fn pattern(ctx: &AppContext, entity_type: &str, subtype: &str, alias: &str, title: &str) {
    paths::save_pattern(
        ctx,
        &Actor::testing_operator(),
        entity_type,
        subtype,
        alias,
        title,
        "",
    )
    .await
    .expect("pattern");
}

async fn alias(ctx: &AppContext, entity_type: &str, id: Uuid) -> Option<String> {
    ctx.paths.alias_of(entity_type, id).await.expect("alias")
}

/// Wait (a few seconds at most) until `id`'s alias is `wanted`: the background job follows a
/// term's moves down its tree.
async fn eventually(ctx: &AppContext, id: Uuid, wanted: &str) {
    for _ in 0..200 {
        if alias(ctx, "term", id).await.as_deref() == Some(wanted) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "the alias of {id} is {:?}, not {wanted}",
        alias(ctx, "term", id).await
    );
}

fn link(id: &str, title: &str, target: LinkTarget) -> MenuLink {
    MenuLink {
        id: id.into(),
        title: title.into(),
        target,
        position: 0,
        enabled: true,
        children: vec![],
    }
}

/// What a visitor learns from an Inertia response: its status, page component and message.
fn shape(response: &TestResponse) -> (StatusCode, Value, Value) {
    let page = response.page();
    (
        response.status,
        json!(page.component),
        Value::Object(page.props.clone())
            .get("message")
            .cloned()
            .unwrap_or(Value::Null),
    )
}

async fn sitemap(visitor: &mut TestClient) -> String {
    let response = visitor.get("/sitemap/1.xml").await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    response.text()
}

async fn resolve_api(visitor: &mut TestClient, path: &str) -> TestResponse {
    visitor
        .get(&format!("/api/v1/paths/resolve?path={path}"))
        .await
}

/// Term pages are at their aliases: generated from the set's pattern with the parents' titles,
/// reached at the alias, redirected to from `/term/<id>`, listed in the sitemap, answered by the
/// web API, and following a move down the tree (leaving redirects at the old addresses).
#[corlith_db::test]
async fn term_pages_have_aliases_from_their_sets_pattern(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(
        ctx,
        "term",
        "topics",
        "topics/{parents}/{title}",
        "{title} ({parents})",
    )
    .await;
    let languages = term(ctx, "Languages", true, None).await;
    let rust = term(ctx, "Rust", true, Some(&languages)).await;
    assert_eq!(
        alias(ctx, "term", languages.id).await.as_deref(),
        Some("/topics/languages")
    );
    assert_eq!(
        alias(ctx, "term", rust.id).await.as_deref(),
        Some("/topics/languages/rust")
    );
    let mut visitor = visitor(&app).await;
    let shown = page(&mut visitor, "/topics/languages/rust", "Site/Term").await;
    assert_eq!(shown.props["term"]["title"], json!("Rust"));
    assert!(
        shown.props["layout"]["canonical_url"]
            .as_str()
            .is_some_and(|url| url.ends_with("/topics/languages/rust")),
        "{}",
        shown.props["layout"]
    );
    assert_eq!(
        shown.props["layout"]["meta"]["title"],
        json!("Rust (Languages)")
    );
    // The child term's address on the parent's page is its alias too.
    let parent = page(&mut visitor, "/topics/languages", "Site/Term").await;
    assert_eq!(
        parent.props["urls"][rust.id.to_string()],
        json!("/topics/languages/rust")
    );
    // The internal path redirects to the alias.
    let internal = visitor.get(&format!("/term/{}", rust.id)).await;
    assert_eq!(internal.status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(internal.location(), Some("/topics/languages/rust"));
    // The sitemap lists both terms at their aliases.
    let listed = sitemap(&mut visitor).await;
    assert!(listed.contains("/topics/languages/rust</loc>"), "{listed}");
    assert!(listed.contains("/topics/languages</loc>"), "{listed}");
    // The web API answers with the term.
    let found = resolve_api(&mut visitor, "/topics/languages/rust").await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.text());
    assert_eq!(found.json()["entity_type"], json!("term"));
    assert_eq!(found.json()["item"], json!(rust.id.to_string()));
    assert_eq!(found.json()["type"], json!("topics"));
    // Renaming the parent moves the child's generated alias too (in the background), and
    // both old addresses redirect to the new ones.
    let mut root = setup_root(&app).await;
    let response = edit_term(&mut root, ctx, languages.id, "Programming", json!({})).await;
    assert!(response.status.is_redirection(), "{}", response.text());
    assert_eq!(
        alias(ctx, "term", languages.id).await.as_deref(),
        Some("/topics/programming")
    );
    eventually(ctx, rust.id, "/topics/programming/rust").await;
    let old = visitor.get("/topics/languages/rust").await;
    assert_eq!(old.status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(old.location(), Some("/topics/programming/rust"));
}

async fn setup_root(app: &corlith_kernel::App) -> TestClient {
    admin(app.context()).await;
    login(app, "root").await
}

/// Save term `id` through the item form as `client`, with `extra` keys (`path`, `menu`).
async fn edit_term(
    client: &mut TestClient,
    ctx: &AppContext,
    id: Uuid,
    title: &str,
    extra: Value,
) -> TestResponse {
    let entity = ctx.entities.get_raw(id).await.expect("stored");
    let mut body = json!({
        "title": title, "published": entity.status, "fields": entity.fields,
        "revision_id": entity.revision_id,
    });
    if let (Value::Object(body), Value::Object(extra)) = (&mut body, extra) {
        body.extend(extra);
    }
    send(
        client,
        Method::PUT,
        &format!("/admin/content/term/{id}"),
        body,
        &format!("/admin/content/term/{id}/edit"),
    )
    .await
}

/// Attack: enumeration of hidden terms through their addresses. A term never published has no
/// alias at all (twentieth review L2); one hidden after it had one: its alias, another
/// spelling of it, the redirect its old alias left, the sitemap, a menu link, and the web API
/// all answer exactly as for a path nobody holds.
#[corlith_db::test]
async fn attack_a_hidden_term_is_not_found_through_any_door(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{title}", "").await;
    let secret = term(ctx, "Secret plan", false, None).await;
    assert_eq!(alias(ctx, "term", secret.id).await, None);
    let mut visitor = visitor(&app).await;
    let unknown = shape(&visitor.inertia_get("/no-such-page").await);
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);
    let answer = visitor.inertia_get(&format!("/term/{}", secret.id)).await;
    assert_eq!(shape(&answer), unknown);
    // Published (its alias made) and renamed (a redirect left at its old address), then hidden.
    resave(ctx, secret.id, "Secret plan", true).await;
    assert_eq!(
        alias(ctx, "term", secret.id).await.as_deref(),
        Some("/secret-plan")
    );
    let mut root = setup_root(&app).await;
    let response = edit_term(&mut root, ctx, secret.id, "Hidden plan", json!({})).await;
    assert!(response.status.is_redirection(), "{}", response.text());
    assert_eq!(
        alias(ctx, "term", secret.id).await.as_deref(),
        Some("/hidden-plan")
    );
    resave(ctx, secret.id, "Hidden plan", false).await;
    for path in [
        "/hidden-plan".to_owned(),
        "/Hidden-Plan".to_owned(),
        format!("/term/{}", secret.id),
    ] {
        let answer = visitor.inertia_get(&path).await;
        assert_eq!(shape(&answer), unknown, "{path}");
        assert!(answer.location().is_none(), "{path}");
    }
    // Its old address redirects only for those who may view it.
    let answer = visitor.inertia_get("/secret-plan").await;
    assert_eq!(shape(&answer), unknown);
    let redirected = root.get("/secret-plan").await;
    assert_eq!(redirected.status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(redirected.location(), Some("/hidden-plan"));
    // Not in the sitemap; not in a menu; not in the web API.
    assert!(!sitemap(&mut visitor).await.contains("plan"));
    paths::save_menu(
        ctx,
        &Actor::testing_operator(),
        "main",
        "Main",
        vec![link("s", "", LinkTarget::Term { id: secret.id })],
    )
    .await
    .expect("menu");
    let home = page(&mut visitor, "/", "Site/Home").await;
    assert_eq!(home.props["layout"]["menus"]["main"], json!([]));
    let home = page(&mut root, "/", "Site/Home").await;
    assert_eq!(
        home.props["layout"]["menus"]["main"][0]["href"],
        json!("/hidden-plan")
    );
    let unknown = resolve_api(&mut visitor, "/no-such-page").await;
    assert_eq!(unknown.json()["error"]["code"], json!("not_found"));
    for path in ["/hidden-plan", "/secret-plan"] {
        let answer = resolve_api(&mut visitor, path).await;
        assert_eq!(answer.status, unknown.status, "{path}");
        assert_eq!(answer.text(), unknown.text(), "{path}");
    }
}

/// Attack: alias hijack between a term and a content item. Paths are one namespace: a term
/// may not take an item's alias (nor an item a term's), nor a reserved or system path — also
/// when both are saved at once.
#[corlith_db::test]
async fn attack_terms_and_items_share_one_namespace(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    let mut root = setup_root(&app).await;
    pattern(ctx, "content", "article", "{title}", "").await;
    pattern(ctx, "term", "topics", "{title}", "").await;
    let about = article(ctx, "About", true, None).await;
    assert_eq!(
        alias(ctx, "content", about.id).await.as_deref(),
        Some("/about")
    );
    // A term asking for the item's alias gets another one; the item keeps its own.
    let tag = term(ctx, "Tag", true, None).await;
    let response = edit_term(
        &mut root,
        ctx,
        tag.id,
        "Tag",
        json!({ "path": { "alias": "/about", "manual": true } }),
    )
    .await;
    assert!(response.status.is_redirection(), "{}", response.text());
    assert_eq!(
        alias(ctx, "term", tag.id).await.as_deref(),
        Some("/about-2")
    );
    assert_eq!(
        alias(ctx, "content", about.id).await.as_deref(),
        Some("/about")
    );
    let mut visitor = visitor(&app).await;
    let shown = page(&mut visitor, "/about", "Site/Entity").await;
    assert_eq!(shown.props["entity"]["title"], json!("About"));
    // A generated term alias does not take it either.
    let same = term(ctx, "About", true, None).await;
    assert_ne!(alias(ctx, "term", same.id).await.as_deref(), Some("/about"));
    // Reserved and system paths are refused to a term's manual alias and to a term pattern.
    for taken in [
        "/admin/x",
        "/term/x",
        "/content/x",
        "/sitemap/1",
        "/api/v1/x",
    ] {
        let response = edit_term(
            &mut root,
            ctx,
            tag.id,
            "Tag",
            json!({ "path": { "alias": taken, "manual": true } }),
        )
        .await;
        let errors = errors_after(
            &mut root,
            &response,
            &format!("/admin/content/term/{}/edit", tag.id),
        )
        .await;
        assert!(errors.get("path.alias").is_some(), "{taken}: {errors}");
    }
    assert!(
        paths::save_pattern(
            ctx,
            &Actor::testing_operator(),
            "term",
            "topics",
            "admin/{title}",
            "",
            ""
        )
        .await
        .is_err()
    );
    // Saved at the same moment, a term and an item asking for one path get two.
    let (item, tagged) = tokio::join!(
        article(ctx, "Same", true, None),
        term(ctx, "Same", true, None)
    );
    let item_path = alias(ctx, "content", item.id).await.expect("item alias");
    let term_path = alias(ctx, "term", tagged.id).await.expect("term alias");
    assert_ne!(item_path, term_path);
    let mut both = [item_path, term_path];
    both.sort();
    assert_eq!(both, ["/same".to_owned(), "/same-2".to_owned()]);
    assert!(
        ctx.paths
            .store()
            .collisions()
            .await
            .expect("collisions")
            .is_empty()
    );
}

/// Attack: pattern tokens leaking what a visitor may not see. A parent that is unpublished,
/// or a `parent` field field access hides from visitors, never names a public address or a
/// page title shown to a visitor.
#[corlith_db::test]
async fn attack_hidden_parents_and_fields_never_name_a_public_address(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(
        ctx,
        "term",
        "topics",
        "{parents}/{title}",
        "{parents} {title}",
    )
    .await;
    // An unpublished parent: its title is in no address of its children.
    let embargo = term(ctx, "Embargoed merger", false, None).await;
    let child = term(ctx, "Press kit", true, Some(&embargo)).await;
    assert_eq!(
        alias(ctx, "term", child.id).await.as_deref(),
        Some("/press-kit")
    );
    // A visible parent behind a `parent` field hidden from visitors: not named either.
    ctx.hooks.register(
        "entity.term.topics.view_fields",
        "probe",
        0,
        handler_fn(|payload: Value| async move {
            Ok(if payload["principal_class"] == json!("administrator") {
                json!({})
            } else {
                json!({ "hidden": [PARENT_FIELD] })
            })
        }),
    );
    let public = term(ctx, "Public parent", true, None).await;
    let below = term(ctx, "Below", true, Some(&public)).await;
    assert_eq!(
        alias(ctx, "term", below.id).await.as_deref(),
        Some("/below")
    );
    let mut visitor = visitor(&app).await;
    let shown = page(&mut visitor, "/below", "Site/Term").await;
    let everything = serde_json::to_string(&shown.props).expect("json");
    assert!(!everything.contains("Public parent"), "{everything}");
    assert_eq!(shown.props["layout"]["meta"]["title"], json!("Below"));
    let shown = page(&mut visitor, "/press-kit", "Site/Term").await;
    let everything = serde_json::to_string(&shown.props).expect("json");
    assert!(!everything.contains("Embargoed"), "{everything}");
    assert!(!sitemap(&mut visitor).await.contains("embargoed"));
}

/// Attack: a limited editor of one term set changing the addresses of another set's terms,
/// of content, or the patterns.
#[corlith_db::test]
async fn attack_a_limited_editor_changes_no_other_address(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    corlith_kernel::terms::create_set(
        ctx,
        &Actor::testing_operator(),
        name("places"),
        "Places",
        "",
    )
    .await
    .expect("set");
    pattern(ctx, "content", "article", "{title}", "").await;
    let about = article(ctx, "About", true, None).await;
    let mine = term(ctx, "Mine", true, None).await;
    let theirs = ctx
        .entities
        .create(
            NewEntity::new(
                name("term"),
                name("places"),
                EntityData::new("Paris").published(true),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("place");
    role(
        ctx,
        "tagger",
        &[
            "admin.access",
            "term.topics.edit_any",
            "term.view_published",
            "content.view_published",
        ],
    )
    .await;
    user(ctx, "tina", &["tagger"]).await;
    let mut tina = login(&app, "tina").await;
    // Another set's term: refused, and nothing changes.
    let response = edit_term(
        &mut tina,
        ctx,
        theirs.id,
        "Paris",
        json!({ "path": { "alias": "/paris-is-mine", "manual": true } }),
    )
    .await;
    assert!(
        matches!(response.status.as_u16(), 403 | 404),
        "{}",
        response.status
    );
    assert_eq!(alias(ctx, "term", theirs.id).await, None);
    // Content: refused.
    let response = send(
        &mut tina,
        Method::PUT,
        &format!("/admin/content/content/{}", about.id),
        json!({ "title": "About", "published": true, "fields": {}, "path": { "alias": "/x", "manual": true } }),
        &format!("/admin/content/content/{}/edit", about.id),
    )
    .await;
    assert!(
        matches!(response.status.as_u16(), 403 | 404),
        "{}",
        response.status
    );
    assert_eq!(
        alias(ctx, "content", about.id).await.as_deref(),
        Some("/about")
    );
    // The alias list, an alias, the patterns and regeneration are the administrators'.
    let stored = ctx
        .paths
        .store()
        .alias_of("content", about.id, corlith_paths::NO_LANGUAGE)
        .await
        .expect("read")
        .expect("alias");
    for (method, path, body) in [
        (
            Method::PUT,
            format!("/admin/paths/{}", stored.id),
            json!({ "path": "/stolen" }),
        ),
        (
            Method::PUT,
            "/admin/paths/patterns/term/places".to_owned(),
            json!({ "alias": "{title}" }),
        ),
        (
            Method::POST,
            "/admin/paths/regenerate".to_owned(),
            json!({ "entity_type": "term" }),
        ),
    ] {
        let response = send(&mut tina, method, &path, body, "/admin").await;
        assert_eq!(response.status, StatusCode::FORBIDDEN, "{path}");
    }
    assert_eq!(
        alias(ctx, "content", about.id).await.as_deref(),
        Some("/about")
    );
    // Their own set's term: may have an alias, never one another item holds.
    let response = edit_term(
        &mut tina,
        ctx,
        mine.id,
        "Mine",
        json!({ "path": { "alias": "/about", "manual": true } }),
    )
    .await;
    assert!(response.status.is_redirection(), "{}", response.text());
    assert_eq!(
        alias(ctx, "term", mine.id).await.as_deref(),
        Some("/about-2")
    );
    assert_eq!(
        alias(ctx, "content", about.id).await.as_deref(),
        Some("/about")
    );
}

/// Attack: a menu editor linking a term (or an item) they may not view. A new link must point
/// at something they may view, of the kind it names; one answer whatever the reason.
#[corlith_db::test]
async fn attack_a_menu_links_only_terms_its_editor_may_view(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    let hidden = term(ctx, "Unannounced", false, None).await;
    let shown = term(ctx, "Announced", true, None).await;
    let item = article(ctx, "Item", true, None).await;
    role(
        ctx,
        "menus",
        &[
            "admin.access",
            "menus.administer",
            "term.view_published",
            "content.view_published",
        ],
    )
    .await;
    user(ctx, "morgan", &["menus"]).await;
    let mut mo = login(&app, "morgan").await;
    let save = |links: Value| json!({ "label": "Main", "links": links });
    let target = |kind: &str, id: Uuid| json!({ "kind": kind, "id": id });
    let mut answers = Vec::new();
    for (kind, id) in [
        ("term", hidden.id),
        ("term", item.id),
        ("item", shown.id),
        ("term", Uuid::now_v7()),
    ] {
        let response = send(
            &mut mo,
            Method::PUT,
            "/admin/menus/main",
            save(json!([{ "id": "x", "title": "", "target": target(kind, id) }])),
            "/admin/menus/main",
        )
        .await;
        let errors = errors_after(&mut mo, &response, "/admin/menus/main").await;
        assert!(errors.get("links.x").is_some(), "{kind} {id}: {errors}");
        answers.push(errors["links.x"].clone());
    }
    // One answer, whatever the reason.
    assert!(
        answers.windows(2).all(|pair| pair[0] == pair[1]),
        "{answers:?}"
    );
    assert!(ctx.paths.menu("main").await.expect("menu").links.is_empty());
    // A term they may view is fine; a link someone who may see more made is kept when they
    // save the menu again.
    paths::save_menu(
        ctx,
        &Actor::testing_operator(),
        "main",
        "Main",
        vec![link("kept", "", LinkTarget::Term { id: hidden.id })],
    )
    .await
    .expect("menu");
    let response = send(
        &mut mo,
        Method::PUT,
        "/admin/menus/main",
        save(json!([
            { "id": "kept", "title": "", "target": target("term", hidden.id) },
            { "id": "new", "title": "", "target": target("term", shown.id) },
        ])),
        "/admin/menus/main",
    )
    .await;
    assert_eq!(response.status.as_u16(), 303, "{}", response.text());
    assert_eq!(response.location(), Some("/admin/menus/main"));
    assert_eq!(ctx.paths.menu("main").await.expect("menu").terms().len(), 2);
    // The editor's form names only what they may view.
    let form = page(&mut mo, "/admin/menus/main", "Admin/Menus/Form").await;
    assert!(form.props["items"].get(hidden.id.to_string()).is_none());
    assert_eq!(
        form.props["items"][shown.id.to_string()]["entity_type"],
        json!("term")
    );
}

/// Menu links to terms: shown at the term's alias with its title (translated where the visitor
/// reads another language), marked active on the term's page with its breadcrumbs, and given
/// only to the term's own `menu_link.term.prepare` handlers.
#[corlith_db::test]
async fn term_links_have_trails_breadcrumbs_and_their_own_hook(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(ctx, "term", "topics", "topics/{title}", "").await;
    let weather = term(ctx, "Weather", true, None).await;
    let item = article(ctx, "Forecast", true, None).await;
    paths::save_menu(
        ctx,
        &Actor::testing_operator(),
        "main",
        "Main",
        vec![
            link("w", "", LinkTarget::Term { id: weather.id }),
            link("f", "", LinkTarget::Item { id: item.id }),
        ],
    )
    .await
    .expect("menu");
    let mut visitor = visitor(&app).await;
    let shown = page(&mut visitor, "/topics/weather", "Site/Term").await;
    let main = &shown.props["layout"]["menus"]["main"];
    assert_eq!(main[0]["title"], json!("Weather"));
    assert_eq!(main[0]["href"], json!("/topics/weather"));
    assert_eq!(main[0]["term"], json!(weather.id.to_string()));
    assert_eq!(main[0]["active"], json!(true));
    let crumbs = &shown.props["layout"]["breadcrumbs"];
    assert_eq!(
        crumbs[crumbs.as_array().map_or(0, Vec::len) - 1]["title"],
        json!("Weather")
    );
    // The term's hook gets the term's link; the content hook does not.
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    for entity_type in ["content", "term"] {
        let seen = std::sync::Arc::clone(&seen);
        ctx.hooks.register(
            paths::hook_menu_links(entity_type),
            "probe",
            0,
            handler_fn(move |mut payload: Value| {
                let seen = std::sync::Arc::clone(&seen);
                async move {
                    seen.lock().expect("seen").push(payload.clone());
                    if payload["entity_type"] == json!("term")
                        && let Some(links) = payload["links"].as_array_mut()
                    {
                        for link in links {
                            link["title"] = json!("Météo du jour");
                        }
                    }
                    Ok(payload)
                }
            }),
        );
    }
    let mut root = setup_root(&app).await;
    let home = page(&mut root, "/", "Site/Home").await;
    let main = &home.props["layout"]["menus"]["main"];
    assert_eq!(main[0]["title"], json!("Météo du jour"));
    assert_eq!(main[1]["title"], json!("Forecast"));
    let seen = seen.lock().expect("seen").clone();
    for payload in &seen {
        let ids: Vec<&Value> = payload["links"]
            .as_array()
            .map(|links| links.iter().map(|link| &link["item"]).collect())
            .unwrap_or_default();
        if payload["entity_type"] == json!("term") {
            assert_eq!(ids, [&json!(weather.id.to_string())]);
        } else {
            assert_eq!(ids, [&json!(item.id.to_string())]);
        }
    }
    assert_eq!(seen.len(), 2, "{seen:?}");
}

/// A stored alias of a type without public pages (an account card's, written behind every
/// writer's back) answers like an unknown path, in pages and the web API.
#[corlith_db::test]
async fn attack_an_alias_of_a_closed_type_is_not_found(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let user = admin(ctx).await;
    let mut tx = ctx.paths.store().db().begin_write().await.expect("tx");
    corlith_paths::store::assign_alias(
        &mut tx,
        &corlith_paths::store::AliasRequest {
            entity_type: corlith_core::ACCOUNT_CARD.to_owned(),
            entity_id: user.id,
            language: corlith_paths::NO_LANGUAGE.to_owned(),
            path: "/people/root".to_owned(),
            manual: true,
            sources: Vec::new(),
            leave_redirect: true,
            displace: false,
            keep_redirects: 10,
        },
    )
    .await
    .expect("alias");
    tx.commit().await.expect("commit");
    assert!(!ctx.paths.routed().contains(corlith_core::ACCOUNT_CARD));
    let mut visitor = visitor(&app).await;
    let unknown = shape(&visitor.inertia_get("/no-such-page").await);
    assert_eq!(shape(&visitor.inertia_get("/people/root").await), unknown);
    let mut root = login(&app, "root").await;
    assert_eq!(
        root.inertia_get("/people/root").await.status,
        StatusCode::NOT_FOUND
    );
    let answer = resolve_api(&mut visitor, "/people/root").await;
    let nothing = resolve_api(&mut visitor, "/no-such-page").await;
    assert_eq!(nothing.json()["error"]["code"], json!("not_found"));
    assert_eq!(
        (answer.status, answer.text()),
        (nothing.status, nothing.text())
    );
}

// ---------------------------------------------------------------------------------------
// Twentieth review: the weak points in time (L1–L6), each written before its fix.

/// Save `id` directly (not through the item form) with `title` and `published`, keeping its
/// fields.
async fn resave(ctx: &AppContext, id: Uuid, title: &str, published: bool) -> Entity {
    let stored = ctx.entities.get_raw(id).await.expect("stored");
    let mut data = EntityData::new(title).published(published);
    data.fields = stored.fields.clone();
    ctx.entities
        .update(id, stored.revision_id, data, RevisionMeta::default())
        .await
        .expect("saved")
}

/// Wait (twenty seconds at most) until `check` holds.
async fn until<F, Fut>(what: &str, check: F)
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    for _ in 0..400 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{what}");
}

/// Every redirect whose source or target contains `text`, by source.
async fn redirects_naming(ctx: &AppContext, text: &str) -> Vec<String> {
    ctx.paths
        .store()
        .list_redirects(text, 0, 200)
        .await
        .expect("redirects")
        .items
        .into_iter()
        .map(|redirect| redirect.source)
        .collect()
}

/// `fr` (prefix `/fr`) beside the site language.
async fn french(ctx: &AppContext) {
    use corlith_kernel::language::{self, Direction, Language};
    let mut settings = ctx.languages.settings().await.expect("languages");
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
}

/// `root` (made by [`admin`]) as a principal.
async fn root_principal(ctx: &AppContext) -> corlith_auth::Principal {
    let user = ctx
        .users
        .find_by_username("root")
        .await
        .expect("read")
        .expect("root");
    ctx.access
        .principal_for(Some(user.id))
        .await
        .expect("principal")
}

fn edit(title: &str, published: bool) -> corlith_kernel::EntityEdit {
    corlith_kernel::EntityEdit {
        title: title.to_owned(),
        published,
        fields: serde_json::Map::new(),
    }
}

/// How many `paths.follow_term` jobs wait to run.
async fn pending_follows(ctx: &AppContext) -> i64 {
    use corlith_db::sea_query::{Expr, ExprTrait, Func, Query};
    let (count,): (i64,) = ctx
        .db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col("id")))
                .from("jobs")
                .and_where(Expr::col("job_type").eq("paths.follow_term"))
                .and_where(Expr::col("state").eq("pending"))
                .to_owned(),
        )
        .await
        .expect("count");
    count
}

/// The id of the site-wide alias of term `id`.
async fn stored_alias_id(ctx: &AppContext, entity_type: &str, id: Uuid) -> Uuid {
    ctx.paths
        .store()
        .alias_of(entity_type, id, corlith_paths::NO_LANGUAGE)
        .await
        .expect("read")
        .expect("alias")
        .id
}

/// Attack (L1): a parent hidden after its children's addresses were made. Unpublished,
/// deleted, or hidden from visitors without any save (field access on `parent`), its title is
/// in no public answer afterwards: not the children's aliases, not the redirects their old
/// aliases left — those are kept (holding their paths, twenty-second review N4) but answer like
/// an unknown path — and not the sitemap.
#[corlith_db::test]
async fn attack_a_parent_hidden_later_names_no_public_address(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{parents}/{title}", "").await;
    let falcon = term(ctx, "Project Falcon", true, None).await;
    let specs = term(ctx, "Specs", true, Some(&falcon)).await;
    assert_eq!(
        alias(ctx, "term", specs.id).await.as_deref(),
        Some("/project-falcon/specs")
    );
    // A rename of the child leaves a redirect at an address naming the parent too.
    resave(ctx, specs.id, "Spec sheet", true).await;
    assert_eq!(
        alias(ctx, "term", specs.id).await.as_deref(),
        Some("/project-falcon/spec-sheet")
    );
    let mut visitor = visitor(&app).await;
    let old = visitor.get("/project-falcon/specs").await;
    assert_eq!(old.status, StatusCode::MOVED_PERMANENTLY);
    // Unpublished: the child follows, and no address names the parent any more, for anyone.
    resave(ctx, falcon.id, "Project Falcon", false).await;
    eventually(ctx, specs.id, "/spec-sheet").await;
    let mut root = setup_root(&app).await;
    for path in ["/project-falcon/specs", "/project-falcon/spec-sheet"] {
        for (who, client) in [("visitor", &mut visitor), ("root", &mut root)] {
            let answer = client.get(path).await;
            assert_eq!(answer.status, StatusCode::NOT_FOUND, "{who} {path}");
            assert!(answer.location().is_none(), "{who} {path}");
        }
    }
    let mut kept = redirects_naming(ctx, "falcon").await;
    kept.sort();
    assert_eq!(
        kept,
        ["/project-falcon/spec-sheet", "/project-falcon/specs"]
    );
    assert!(!sitemap(&mut visitor).await.contains("falcon"));
    // Deleted: the same.
    let old_project = term(ctx, "Old project", true, None).await;
    let notes = term(ctx, "Notes", true, Some(&old_project)).await;
    assert_eq!(
        alias(ctx, "term", notes.id).await.as_deref(),
        Some("/old-project/notes")
    );
    ctx.entities.delete(old_project.id).await.expect("deleted");
    eventually(ctx, notes.id, "/notes").await;
    assert_eq!(
        root.get("/old-project/notes").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        visitor.get("/old-project/notes").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        redirects_naming(ctx, "old-project").await,
        ["/old-project/notes"]
    );
    // Hidden without any save (field access hides `parent` from visitors from now on): the
    // alias answers like an unknown path at once, for everyone; the page is at its internal
    // path (no redirect to the stale alias), the sitemap does not name it, and asking queues
    // nothing (twenty-second review N1): the alias follows at the item's next save.
    let codename = term(ctx, "Codename", true, None).await;
    let docs = term(ctx, "Docs", true, Some(&codename)).await;
    assert_eq!(
        alias(ctx, "term", docs.id).await.as_deref(),
        Some("/codename/docs")
    );
    ctx.hooks.register(
        "entity.term.topics.view_fields",
        "probe",
        0,
        handler_fn(|payload: Value| async move {
            Ok(if payload["principal_class"] == json!("administrator") {
                json!({})
            } else {
                json!({ "hidden": [PARENT_FIELD] })
            })
        }),
    );
    for (who, client) in [("visitor", &mut visitor), ("root", &mut root)] {
        let answer = client.get("/codename/docs").await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{who}");
        assert!(answer.location().is_none(), "{who}");
    }
    // Shown at its internal path; never redirected to the stale address.
    let internal = visitor.get(&format!("/term/{}", docs.id)).await;
    assert_eq!(internal.status, StatusCode::OK);
    assert!(!sitemap(&mut visitor).await.contains("/codename/docs"));
    resave(ctx, docs.id, "Docs", true).await;
    eventually(ctx, docs.id, "/docs").await;
    assert_eq!(redirects_naming(ctx, "codename").await, ["/codename/docs"]);
    for (who, client) in [("visitor", &mut visitor), ("root", &mut root)] {
        let answer = client.get("/codename/docs").await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{who}");
        assert!(answer.location().is_none(), "{who}");
    }
}

/// Attack (L1, translations): a parent's translation hidden after a child's translation got
/// an address naming it. The child's alias in that language follows, and its old address
/// answers like an unknown path (the redirect it left holds the path but answers nobody).
#[corlith_db::test]
async fn attack_a_hidden_parent_translation_names_no_public_address(db: Db) {
    use corlith_kernel::language::translation;
    let app = site(db).await;
    let ctx = app.context();
    french(ctx).await;
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{parents}/{title}", "").await;
    admin(ctx).await;
    let root = root_principal(ctx).await;
    let falcon = term(ctx, "Falcon", true, None).await;
    let faucon = translation::add(ctx, &root, falcon.id, "fr", None, edit("Faucon", true))
        .await
        .expect("translated");
    let specs = term(ctx, "Specs", true, Some(&falcon)).await;
    translation::add(ctx, &root, specs.id, "fr", None, edit("Fiches", true))
        .await
        .expect("translated");
    let in_french = || async {
        ctx.paths
            .alias_of_in("term", specs.id, "fr")
            .await
            .expect("alias")
    };
    assert_eq!(in_french().await.as_deref(), Some("/faucon/fiches"));
    let stored = ctx.entities.get_raw(faucon.id).await.expect("stored");
    translation::save(
        ctx,
        &root,
        faucon.id,
        stored.revision_id,
        edit("Faucon", false),
        false,
    )
    .await
    .expect("unpublished");
    until("the French alias follows its parent", || async {
        in_french().await.as_deref() == Some("/falcon/fiches")
    })
    .await;
    let mut visitor = visitor(&app).await;
    let mut signed_in = login(&app, "root").await;
    for (who, client) in [("visitor", &mut visitor), ("root", &mut signed_in)] {
        let answer = client.get("/fr/faucon/fiches").await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{who}");
        assert!(answer.location().is_none(), "{who}");
    }
    assert_eq!(redirects_naming(ctx, "faucon").await, ["/faucon/fiches"]);
}

/// Attack (L2): a draft holding its title's address. A term or an item that was never
/// published gets no generated alias (and a published one that is hidden again keeps the one
/// it had, whatever its title becomes), so a public item asking for that title's address
/// gets it — no `-2` tells anyone a hidden item holds it.
#[corlith_db::test]
async fn attack_a_draft_claims_no_address(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{title}", "").await;
    pattern(ctx, "content", "article", "{title}", "").await;
    let draft_term = term(ctx, "Acme acquisition", false, None).await;
    assert_eq!(alias(ctx, "term", draft_term.id).await, None);
    let public = article(ctx, "Acme acquisition", true, None).await;
    assert_eq!(
        alias(ctx, "content", public.id).await.as_deref(),
        Some("/acme-acquisition")
    );
    let draft_item = article(ctx, "Merger talks", false, None).await;
    assert_eq!(alias(ctx, "content", draft_item.id).await, None);
    let public_term = term(ctx, "Merger talks", true, None).await;
    assert_eq!(
        alias(ctx, "term", public_term.id).await.as_deref(),
        Some("/merger-talks")
    );
    // Published once, then hidden and retitled: it keeps its public address, and its new title
    // names none.
    let once = term(ctx, "Alpha", true, None).await;
    assert_eq!(alias(ctx, "term", once.id).await.as_deref(), Some("/alpha"));
    resave(ctx, once.id, "Alpha", false).await;
    resave(ctx, once.id, "Secret beta", false).await;
    assert_eq!(alias(ctx, "term", once.id).await.as_deref(), Some("/alpha"));
    let beta = article(ctx, "Secret beta", true, None).await;
    assert_eq!(
        alias(ctx, "content", beta.id).await.as_deref(),
        Some("/secret-beta")
    );
    // Published, the draft gets its address (the next free one).
    resave(ctx, draft_term.id, "Acme acquisition", true).await;
    assert_eq!(
        alias(ctx, "term", draft_term.id).await.as_deref(),
        Some("/acme-acquisition-2")
    );
    // Through the item form too: a draft saved with "follow the pattern" gets none.
    let mut root = setup_root(&app).await;
    let hidden = term(ctx, "Never shown", false, None).await;
    let response = edit_term(
        &mut root,
        ctx,
        hidden.id,
        "Never shown either",
        json!({ "path": { "alias": "", "manual": false } }),
    )
    .await;
    assert!(response.status.is_redirection(), "{}", response.text());
    assert_eq!(alias(ctx, "term", hidden.id).await, None);
}

/// Save article `id` directly with the title `title`.
async fn rename_article(ctx: &AppContext, id: Uuid, title: &str) {
    resave(ctx, id, title, true).await;
}

/// Attack (L3): squatting another item's old address. A generated alias — a typed-in tag's
/// (`term.<set>.create` creates it published) or anyone's — and a manual alias of someone who
/// does not manage redirects take the next free address instead of another item's automatic
/// redirect; only an administrator of redirects may take it, and that is audited.
#[corlith_db::test]
async fn attack_a_new_alias_never_takes_another_items_redirect(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(ctx, "content", "article", "{title}", "").await;
    pattern(ctx, "term", "topics", "{title}", "").await;
    let offer = article(ctx, "Old offer", true, None).await;
    rename_article(ctx, offer.id, "New offer").await;
    assert_eq!(
        alias(ctx, "content", offer.id).await.as_deref(),
        Some("/new-offer")
    );
    let tag = term(ctx, "Old offer", true, None).await;
    assert_eq!(
        alias(ctx, "term", tag.id).await.as_deref(),
        Some("/old-offer-2"),
        "L3: a new tag took another item's old address"
    );
    let mut visitor = visitor(&app).await;
    let old = visitor.get("/old-offer").await;
    assert_eq!(old.status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(old.location(), Some("/new-offer"));
    // A term editor's manual alias: the next free one too.
    role(
        ctx,
        "tagger",
        &[
            "admin.access",
            "term.topics.edit_any",
            "term.view_published",
        ],
    )
    .await;
    user(ctx, "tina", &["tagger"]).await;
    let mut tina = login(&app, "tina").await;
    let other = term(ctx, "Other", true, None).await;
    let response = edit_term(
        &mut tina,
        ctx,
        other.id,
        "Other",
        json!({ "path": { "alias": "/old-offer", "manual": true } }),
    )
    .await;
    assert!(response.status.is_redirection(), "{}", response.text());
    assert_eq!(
        alias(ctx, "term", other.id).await.as_deref(),
        Some("/old-offer-3")
    );
    // An administrator of aliases who does not manage redirects: the next free one.
    role(ctx, "aliases", &["admin.access", "paths.administer"]).await;
    let alice = user(ctx, "alice", &["aliases"]).await;
    let given = paths::set_alias(
        ctx,
        &Actor::user(alice.id),
        stored_alias_id(ctx, "term", tag.id).await,
        "/old-offer",
    )
    .await
    .expect("set");
    assert_eq!(given, "/old-offer-2");
    assert_eq!(
        visitor.get("/old-offer").await.location(),
        Some("/new-offer")
    );
    // The item may take its own old address back (and leave it again).
    rename_article(ctx, offer.id, "Old offer").await;
    assert_eq!(
        alias(ctx, "content", offer.id).await.as_deref(),
        Some("/old-offer")
    );
    rename_article(ctx, offer.id, "New offer").await;
    // An administrator who manages redirects may take it: audited with what it displaced.
    let taken = paths::set_alias(
        ctx,
        &Actor::testing_operator(),
        stored_alias_id(ctx, "term", tag.id).await,
        "/old-offer",
    )
    .await
    .expect("set");
    assert_eq!(taken, "/old-offer");
    let audit = corlith_kernel::governance::audit_log(
        ctx,
        &corlith_kernel::governance::AuditQuery {
            action: Some(paths::ALIAS_UPDATE.name().to_owned()),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .expect("audit");
    let last = &audit.entries[0].summary;
    assert_eq!(last["after"], json!("/old-offer"), "{last}");
    assert_eq!(
        last["displaced"][0]["source"],
        json!("/old-offer"),
        "{last}"
    );
}

/// Attack (L5): an address under a language's URL prefix. A request for `/fr/x` is read as
/// `/x` in French, so an alias `/fr/x` is unreachable and its links show whatever holds `/x`.
/// No writer stores one — the item form, the alias editor, the patterns (`{language}`, a
/// parent's title), redirects — and a language whose prefix an address holds is refused.
#[corlith_db::test]
async fn attack_an_address_never_starts_with_a_language_prefix(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    french(ctx).await;
    topics(ctx).await;
    pattern(ctx, "content", "article", "{title}", "").await;
    let mut root = setup_root(&app).await;
    // A term written in French under `{language}/{title}` would be `/fr/pomme`.
    pattern(ctx, "term", "topics", "{language}/{title}", "").await;
    let pomme = ctx
        .entities
        .create(
            NewEntity::new(
                name("term"),
                name("topics"),
                EntityData::new("Pomme").published(true).language("fr"),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("term");
    let apple = article(ctx, "Pomme", true, None).await;
    assert_eq!(
        alias(ctx, "content", apple.id).await.as_deref(),
        Some("/pomme")
    );
    // What a visitor gets at `/fr/pomme`: the article, in French — never the term, whose
    // address it would be.
    let mut visitor = visitor(&app).await;
    let shown = page(&mut visitor, "/fr/pomme", "Site/Entity").await;
    assert_eq!(shown.props["entity"]["title"], json!("Pomme"));
    let pomme_alias = alias(ctx, "term", pomme.id).await;
    assert!(
        pomme_alias
            .as_deref()
            .is_none_or(|path| path != "/fr" && !path.starts_with("/fr/")),
        "L5: the French term has the unreachable alias {pomme_alias:?}"
    );
    // The item form and the alias editor refuse such an alias.
    let edit_page = format!("/admin/content/content/{}/edit", apple.id);
    let response = send(
        &mut root,
        Method::PUT,
        &format!("/admin/content/content/{}", apple.id),
        json!({
            "title": "Pomme", "published": true, "fields": { "body": "Body text" },
            "path": { "alias": "/fr/pomme", "manual": true },
        }),
        &edit_page,
    )
    .await;
    let errors = errors_after(&mut root, &response, &edit_page).await;
    assert!(errors.get("path.alias").is_some(), "{errors}");
    let stored = stored_alias_id(ctx, "content", apple.id).await;
    for wanted in ["/fr/pomme", "/fr"] {
        assert!(
            paths::set_alias(ctx, &Actor::testing_operator(), stored, wanted)
                .await
                .is_err(),
            "{wanted}"
        );
    }
    assert_eq!(
        alias(ctx, "content", apple.id).await.as_deref(),
        Some("/pomme")
    );
    // A parent titled like a prefix names no child's address under it either.
    pattern(ctx, "term", "topics", "{parents}/{title}", "").await;
    let fr = term(ctx, "FR", true, None).await;
    let child = term(ctx, "Child", true, Some(&fr)).await;
    let child_alias = alias(ctx, "term", child.id).await;
    assert!(
        child_alias
            .as_deref()
            .is_none_or(|path| !path.starts_with("/fr/")),
        "{child_alias:?}"
    );
    // A redirect from under it: refused.
    assert!(
        paths::save_redirect(
            ctx,
            &Actor::testing_operator(),
            None,
            "/fr/old",
            "/pomme",
            301
        )
        .await
        .is_err()
    );
    // A language whose prefix an address already holds is refused.
    let held = article(ctx, "Held", true, None).await;
    paths::set_alias(
        ctx,
        &Actor::testing_operator(),
        stored_alias_id(ctx, "content", held.id).await,
        "/de/held",
    )
    .await
    .expect("set");
    let mut settings = ctx.languages.settings().await.expect("languages");
    settings.languages.push(corlith_kernel::language::Language {
        code: "de".into(),
        name: "Deutsch".into(),
        direction: corlith_kernel::language::Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    assert!(
        corlith_kernel::language::save_settings(ctx, &Actor::testing_operator(), settings.clone())
            .await
            .is_err()
    );
    assert!(
        paths::under_language_prefixes(ctx)
            .await
            .expect("checked")
            .is_empty()
    );
    // Stored behind the gate's back (as before prefixes were claimed): `corlith db
    // check-paths` reports the address under it.
    ctx.config
        .set(
            "language.settings",
            &serde_json::to_value(&settings).expect("json"),
        )
        .await
        .expect("stored");
    let under = paths::under_language_prefixes(ctx).await.expect("checked");
    assert!(
        under
            .iter()
            .any(|found| found.path == "/de/held" && found.language == "de"),
        "{under:?}"
    );
}

/// L4: the follow job is queued only when the term's descendants name it (`{parents}`) and
/// something they name changed; one waits per term however often it is saved; a tree save
/// queues one; and the redirects an item's moves leave are capped (the newest kept).
#[corlith_db::test]
async fn the_follow_job_runs_only_when_needed_and_redirects_are_capped(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    admin(ctx).await;
    // What follows the role changes above is carried out after their commits (twenty-fourth
    // review Q1): done before jobs are counted.
    until("the gate changes' follow-ups were carried out", || async {
        waiting_follow_ups(ctx).await == 0
    })
    .await;
    let top = term(ctx, "Top", true, None).await;
    let below = term(ctx, "Below", true, Some(&top)).await;
    let other = term(ctx, "Other", true, None).await;
    let under_other = term(ctx, "Under other", true, Some(&other)).await;
    // No pattern, or one without `{parents}`: nothing to follow.
    resave(ctx, top.id, "Top renamed", true).await;
    assert_eq!(pending_follows(ctx).await, 0);
    pattern(ctx, "term", "topics", "topics/{title}", "").await;
    resave(ctx, top.id, "Top again", true).await;
    assert_eq!(pending_follows(ctx).await, 0);
    // With `{parents}`: a rename queues one job, and further saves wait in it.
    pattern(ctx, "term", "topics", "{parents}/{title}", "").await;
    resave(ctx, top.id, "Top once more", true).await;
    assert_eq!(pending_follows(ctx).await, 1);
    resave(ctx, top.id, "Top for the last time", true).await;
    resave(ctx, top.id, "Top for the last time", false).await;
    assert_eq!(pending_follows(ctx).await, 1);
    // A save that changes nothing the descendants name queues nothing.
    resave(ctx, other.id, "Other", true).await;
    assert_eq!(pending_follows(ctx).await, 1);
    // A tree save moving several terms queues one job.
    let principal = root_principal(ctx).await;
    let entries = vec![
        corlith_kernel::terms::TreeEntry {
            id: other.id,
            parent: Some(top.id),
            position: 0,
        },
        corlith_kernel::terms::TreeEntry {
            id: below.id,
            parent: Some(other.id),
            position: 0,
        },
        corlith_kernel::terms::TreeEntry {
            id: under_other.id,
            parent: Some(top.id),
            position: 1,
        },
    ];
    corlith_kernel::terms::save_tree(ctx, &principal, &name("topics"), &entries)
        .await
        .expect("tree saved");
    assert_eq!(pending_follows(ctx).await, 2);
    // Every rename of an item leaves a redirect, but only the newest few are kept.
    pattern(ctx, "content", "article", "{title}", "").await;
    let item = article(ctx, "Name 0", true, None).await;
    let kept = ctx
        .paths
        .settings()
        .await
        .expect("settings")
        .redirects_per_item;
    assert!(kept >= 1);
    for index in 1..=(kept + 3) {
        rename_article(ctx, item.id, &format!("Name {index}")).await;
    }
    let sources = redirects_naming(ctx, "/name-").await;
    assert_eq!(sources.len(), kept as usize, "{sources:?}");
    let newest = format!("/name-{}", kept + 2);
    assert!(sources.contains(&newest), "{sources:?}");
    assert!(!sources.contains(&"/name-0".to_owned()), "{sources:?}");
}

/// L6 and listing claims: a parent whose title makes a child's address a listing's claimed
/// path, or a reserved one, gives that child no such address — and one child whose address
/// cannot be made does not stop the others from following.
#[corlith_db::test]
async fn attack_a_parent_title_never_takes_a_claimed_or_reserved_path(db: Db) {
    use corlith_entity::{FieldDefinition, Subtype};
    let app = site(db).await;
    let ctx = app.context();
    topics(ctx).await;
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("story"), "Story").with_field(
                FieldDefinition::new(name("topic"), "Topic", name("entity_reference"))
                    .cardinality(corlith_entity::Cardinality::Unlimited)
                    .settings(json!({ "target_type": "term", "target_subtypes": ["topics"] })),
            ),
        )
        .await
        .expect("subtype");
    let listing: corlith_listing::Listing = serde_json::from_value(json!({
        "name": "news",
        "label": "News",
        "entity_type": "content",
        "subtypes": ["story"],
        "page_size": 2,
        "sort": [{ "by": "title" }],
        "page": { "path": "/news", "title": "News" },
        "parameter": { "kind": "term", "field": "topic", "required": true },
    }))
    .expect("a listing");
    corlith_kernel::listings::save(ctx, &Actor::testing_operator(), listing, true)
        .await
        .expect("listing");
    pattern(ctx, "term", "topics", "{parents}/{title}", "").await;
    let alpha = term(ctx, "Alpha", true, None).await;
    let today = term(ctx, "Today", true, Some(&alpha)).await;
    let deep = term(ctx, "Deep", true, Some(&today)).await;
    assert_eq!(
        alias(ctx, "term", deep.id).await.as_deref(),
        Some("/alpha/today/deep")
    );
    // Renamed "News": `/news/today` is the listing's (one segment below its page), and so is
    // every suffixed form of it; `/news/today/deep` is free.
    resave(ctx, alpha.id, "News", true).await;
    assert_eq!(
        alias(ctx, "term", alpha.id).await.as_deref(),
        Some("/news-2")
    );
    eventually(ctx, deep.id, "/news/today/deep").await;
    let today_alias = alias(ctx, "term", today.id).await;
    assert!(
        today_alias
            .as_deref()
            .is_none_or(|path| !path.starts_with("/news/")),
        "{today_alias:?}"
    );
    // A parent titled like a reserved prefix: no child is given an address under it.
    let admin_term = term(ctx, "Admin", true, None).await;
    assert_eq!(alias(ctx, "term", admin_term.id).await, None);
    let panel = term(ctx, "Panel", true, Some(&admin_term)).await;
    assert_eq!(alias(ctx, "term", panel.id).await, None);
}

/// Review stages: a pending version's title never names an address — not through the item
/// form, the after-save handler, nor the regeneration an administrator starts. A regression
/// check of the whole path, not of one guard (twenty-second review): a pending version reaches
/// no alias writer (a save in review stages hands the form and the after-save handler the
/// row, and the paths module does not listen to pending saves), and the writers' own re-reads
/// of the row are a second layer — with both re-reads removed it still passes.
#[corlith_db::test]
async fn a_pending_title_never_reaches_an_alias_writer(db: Db) {
    use corlith_entity::{FieldDefinition, Subtype};
    use corlith_kernel::stages::items::{MoveRequest, Version};
    use corlith_kernel::stages::{self, StageSet};
    let app = site(db).await;
    let ctx = app.context();
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("report"), "Report")
                .with_field(FieldDefinition::new(name("body"), "Body", name("text"))),
        )
        .await
        .expect("subtype");
    let set: StageSet = serde_json::from_value(json!({
        "name": "editorial",
        "label": "Editorial review",
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "published", "label": "Published", "live": true }
        ],
        "start": "draft",
        "moves": [
            { "name": "publish", "label": "Publish", "from": ["draft"], "to": "published" }
        ],
        "subtypes": ["report"]
    }))
    .expect("set");
    stages::config::save(ctx, &Actor::testing_operator(), set, true)
        .await
        .expect("stage set");
    pattern(ctx, "content", "report", "{title}", "").await;
    role(
        ctx,
        "writer",
        &[
            "admin.access",
            "content.report.create",
            "content.report.edit_any",
            "content.view_published",
            "content.view_unpublished",
            "stage_move.editorial.publish",
        ],
    )
    .await;
    let wanda = user(ctx, "wanda", &["writer"]).await;
    let writer = ctx
        .access
        .principal_for(Some(wanda.id))
        .await
        .expect("principal");
    let draft = ctx
        .entity_access
        .create(
            &writer,
            name("content"),
            name("report"),
            edit("Live report", false),
        )
        .await
        .expect("draft");
    let live = ctx
        .entity_access
        .make_move(
            &writer,
            draft.id,
            draft.revision_id,
            Version::Latest,
            &MoveRequest::new("publish", ""),
        )
        .await
        .expect("published");
    assert_eq!(
        alias(ctx, "content", live.id).await.as_deref(),
        Some("/live-report")
    );
    // A pending version with an embargoed title, saved through the form.
    let mut client = login(&app, "wanda").await;
    let form_path = format!("/admin/content/content/{}/edit", live.id);
    let form = page(&mut client, &form_path, "Admin/Content/Form").await;
    let revision = form.props["stages"]["latest_revision_id"].clone();
    let response = send(
        &mut client,
        Method::PUT,
        &format!("/admin/content/content/{}", live.id),
        json!({
            "title": "Embargoed name", "published": false, "fields": { "body": "Words" },
            "entry_form": "default", "revision_id": revision,
            "path": { "alias": "", "manual": false },
        }),
        &form_path,
    )
    .await;
    assert!(response.status.is_redirection(), "{}", response.text());
    assert_eq!(
        ctx.entities.get_raw(live.id).await.expect("row").title,
        "Live report"
    );
    assert_eq!(
        alias(ctx, "content", live.id).await.as_deref(),
        Some("/live-report")
    );
    // A regeneration reads the row too.
    paths::enqueue_regenerate(ctx, &Actor::testing_operator(), "content", "report")
        .await
        .expect("queued");
    let mut status = None;
    for _ in 0..400 {
        status = paths::regenerate_status(ctx).await.expect("status");
        if status
            .as_ref()
            .is_some_and(|status| status["state"] == json!("done"))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        status.as_ref().map(|status| status["state"].clone()),
        Some(json!("done")),
        "{status:?}"
    );
    assert_eq!(
        alias(ctx, "content", live.id).await.as_deref(),
        Some("/live-report")
    );
    assert_eq!(
        redirects_naming(ctx, "embargoed").await,
        Vec::<String>::new()
    );
    let mut visitor = visitor(&app).await;
    assert_eq!(
        visitor.get("/embargoed-name").await.status,
        StatusCode::NOT_FOUND
    );
}

// ---------------------------------------------------------------------------------------
// Twenty-second review (`docs/security/reviews/2026-12-17-twenty-second-review.md`)
// ---------------------------------------------------------------------------------------

/// How many `paths.follow_term` jobs exist, whatever their state.
async fn follow_jobs(ctx: &AppContext) -> i64 {
    use corlith_db::sea_query::{Expr, ExprTrait, Func, Query};
    let (count,): (i64,) = ctx
        .db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col("id")))
                .from("jobs")
                .and_where(Expr::col("job_type").eq("paths.follow_term"))
                .to_owned(),
        )
        .await
        .expect("count");
    count
}

/// How many `paths.follow_term` jobs are waiting or running.
async fn unfinished_follows(ctx: &AppContext) -> i64 {
    use corlith_db::sea_query::{Expr, ExprTrait, Func, Query};
    let (count,): (i64,) = ctx
        .db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col("id")))
                .from("jobs")
                .and_where(Expr::col("job_type").eq("paths.follow_term"))
                .and_where(Expr::col("state").is_in(["pending", "running"]))
                .to_owned(),
        )
        .await
        .expect("count");
    count
}

/// Hide `parent` from visitors who are not signed in by field access (a `view_fields` handler
/// registered in process: no save, no change through the gate).
fn hide_parent_field(ctx: &AppContext) {
    ctx.hooks.register(
        "entity.term.topics.view_fields",
        "probe",
        0,
        handler_fn(|payload: Value| async move {
            Ok(if payload["principal_class"] == json!("administrator") {
                json!({})
            } else {
                json!({ "hidden": [PARENT_FIELD] })
            })
        }),
    );
}

/// Attack (N2): an alias made manual — by the alias editor or the item form, at the address it
/// had, or with only its own segment changed — still names its parent's title, so once the
/// parent is hidden it answers like an unknown path for everyone, as a generated one does.
#[corlith_db::test]
async fn attack_a_manual_alias_keeps_the_titles_it_names(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{parents}/{title}", "").await;
    let falcon = term(ctx, "Project Falcon", true, None).await;
    let specs = term(ctx, "Specs", true, Some(&falcon)).await;
    let notes = term(ctx, "Notes", true, Some(&falcon)).await;
    let plans = term(ctx, "Plans", true, Some(&falcon)).await;
    assert_eq!(
        alias(ctx, "term", specs.id).await.as_deref(),
        Some("/project-falcon/specs")
    );
    // The alias editor, where the alias is.
    let given = paths::set_alias(
        ctx,
        &Actor::testing_operator(),
        stored_alias_id(ctx, "term", specs.id).await,
        "/project-falcon/specs",
    )
    .await
    .expect("set");
    assert_eq!(given, "/project-falcon/specs");
    // The item form, unticking "follow the pattern" while it shows the current address.
    let mut root = setup_root(&app).await;
    let response = edit_term(
        &mut root,
        ctx,
        notes.id,
        "Notes",
        json!({ "path": { "alias": "/project-falcon/notes", "manual": true } }),
    )
    .await;
    assert!(response.status.is_redirection(), "{}", response.text());
    // The alias editor, changing only the item's own segment.
    let given = paths::set_alias(
        ctx,
        &Actor::testing_operator(),
        stored_alias_id(ctx, "term", plans.id).await,
        "/project-falcon/blueprints",
    )
    .await
    .expect("set");
    assert_eq!(given, "/project-falcon/blueprints");
    resave(ctx, falcon.id, "Project Falcon", false).await;
    let mut visitor = visitor(&app).await;
    for path in [
        "/project-falcon/specs",
        "/project-falcon/notes",
        "/project-falcon/blueprints",
    ] {
        for (who, client) in [("visitor", &mut visitor), ("root", &mut root)] {
            let answer = client.get(path).await;
            assert_eq!(answer.status, StatusCode::NOT_FOUND, "N2: {who} {path}");
            assert!(answer.location().is_none(), "{who} {path}");
        }
    }
    assert!(!sitemap(&mut visitor).await.contains("falcon"));
}

/// Attack (N3): a published translation of an item that is not published claims no address: a
/// public item with the translation's title gets that address, no `-2`. Once the item is
/// published, its translation gets one.
#[corlith_db::test]
async fn attack_a_translation_of_a_hidden_item_claims_no_address(db: Db) {
    use corlith_kernel::language::translation;
    let app = app(db).await;
    let ctx = app.context();
    french(ctx).await;
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{title}", "").await;
    pattern(ctx, "content", "article", "{title}", "").await;
    admin(ctx).await;
    let root = root_principal(ctx).await;
    let acme = term(ctx, "Acme acquisition", false, None).await;
    translation::add(ctx, &root, acme.id, "fr", None, edit("Rachat Acme", true))
        .await
        .expect("translated");
    let in_french = || async {
        ctx.paths
            .alias_of_in("term", acme.id, "fr")
            .await
            .expect("alias")
    };
    assert_eq!(
        in_french().await,
        None,
        "N3: the translation claimed an address"
    );
    let public = article(ctx, "Rachat Acme", true, None).await;
    assert_eq!(
        alias(ctx, "content", public.id).await.as_deref(),
        Some("/rachat-acme")
    );
    resave(ctx, acme.id, "Acme acquisition", true).await;
    assert_eq!(
        alias(ctx, "term", acme.id).await.as_deref(),
        Some("/acme-acquisition")
    );
    assert_eq!(in_french().await.as_deref(), Some("/rachat-acme-2"));
}

/// Attack (N4): an ancestor's editor erasing or pushing out its descendants' old addresses.
/// Hidden and published again, the parent leaves every earlier redirect of its children in
/// place (answering like an unknown path while it is hidden, so nobody else takes the path
/// meanwhile); renamed again and again, the old addresses its renames push out of each child's
/// history are audited with the follow job.
#[corlith_db::test]
async fn attack_an_ancestors_editor_erases_no_history(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{parents}/{title}", "").await;
    let falcon = term(ctx, "Falcon", true, None).await;
    let specs = term(ctx, "Specs", true, Some(&falcon)).await;
    resave(ctx, specs.id, "Spec sheet", true).await;
    assert_eq!(
        alias(ctx, "term", specs.id).await.as_deref(),
        Some("/falcon/spec-sheet")
    );
    resave(ctx, falcon.id, "Falcon", false).await;
    eventually(ctx, specs.id, "/spec-sheet").await;
    let mut history = redirects_naming(ctx, "/falcon/").await;
    history.sort();
    assert_eq!(
        history,
        ["/falcon/spec-sheet", "/falcon/specs"],
        "N4: hiding the parent erased its children's history"
    );
    let mut visitor = visitor(&app).await;
    let mut root = setup_root(&app).await;
    for path in ["/falcon/specs", "/falcon/spec-sheet"] {
        for (who, client) in [("visitor", &mut visitor), ("root", &mut root)] {
            let answer = client.get(path).await;
            assert_eq!(answer.status, StatusCode::NOT_FOUND, "{who} {path}");
            assert!(answer.location().is_none(), "{who} {path}");
        }
    }
    // Nobody takes such an address meanwhile.
    let other = term(ctx, "Other", true, None).await;
    let response = edit_term(
        &mut root,
        ctx,
        other.id,
        "Other",
        json!({ "path": { "alias": "/falcon/specs", "manual": true } }),
    )
    .await;
    assert!(response.status.is_redirection(), "{}", response.text());
    assert_eq!(
        alias(ctx, "term", other.id).await.as_deref(),
        Some("/falcon/specs-2")
    );
    // Published again: the history answers again.
    resave(ctx, falcon.id, "Falcon", true).await;
    eventually(ctx, specs.id, "/falcon/spec-sheet").await;
    let back = visitor.get("/falcon/specs").await;
    assert_eq!(back.status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(back.location(), Some("/falcon/spec-sheet"));
    // Renamed past the cap: what each rename pushes out is audited.
    let kept = ctx
        .paths
        .settings()
        .await
        .expect("settings")
        .redirects_per_item;
    for index in 1..=kept {
        resave(ctx, falcon.id, &format!("Falcon {index}"), true).await;
        eventually(ctx, specs.id, &format!("/falcon-{index}/spec-sheet")).await;
    }
    until("every follow job finished", || async {
        unfinished_follows(ctx).await == 0
    })
    .await;
    let audit = corlith_kernel::governance::audit_log(
        ctx,
        &corlith_kernel::governance::AuditQuery {
            action: Some(paths::ALIAS_FOLLOW.name().to_owned()),
            limit: 100,
            ..Default::default()
        },
    )
    .await
    .expect("audit");
    let recorded = serde_json::to_string(&audit.entries).expect("json");
    assert!(
        recorded.contains("\"/falcon/specs\""),
        "N4: an address pushed out of a child's history was not audited: {recorded}"
    );
}

/// Attack (N1): a visitor who is not signed in makes the site write. Asking for an address
/// that names a title no longer public — its page, the sitemap, its internal path — answers
/// like an unknown path and queues nothing.
#[corlith_db::test]
async fn attack_a_visitor_queues_no_work(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{parents}/{title}", "").await;
    let codename = term(ctx, "Codename", true, None).await;
    let docs = term(ctx, "Docs", true, Some(&codename)).await;
    assert_eq!(
        alias(ctx, "term", docs.id).await.as_deref(),
        Some("/codename/docs")
    );
    hide_parent_field(ctx);
    // The follow-ups of the gate changes made so far are carried out after their commits
    // (twenty-fourth review Q1): done before jobs are counted.
    until("the gate changes' follow-ups were carried out", || async {
        waiting_follow_ups(ctx).await == 0
    })
    .await;
    let before = follow_jobs(ctx).await;
    let mut visitor = visitor(&app).await;
    for _ in 0..3 {
        assert_eq!(
            visitor.get("/codename/docs").await.status,
            StatusCode::NOT_FOUND
        );
        assert!(!sitemap(&mut visitor).await.contains("/codename/docs"));
        visitor.get(&format!("/term/{}", docs.id)).await;
    }
    assert_eq!(
        follow_jobs(ctx).await,
        before,
        "N1: a visitor's requests queued jobs"
    );
}

/// L1 through the cache (twenty-second review, missing test 1): a permission change made
/// through the gate — no save — hides an address naming a title no longer public at once,
/// with the page and decision caches in use (no read hooks), and queues its regeneration.
#[corlith_db::test]
async fn a_permission_change_hides_a_stale_address_at_once_and_queues_its_regeneration(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{parents}/{title}", "").await;
    let falcon = term(ctx, "Falcon", true, None).await;
    let specs = term(ctx, "Specs", true, Some(&falcon)).await;
    assert_eq!(
        alias(ctx, "term", specs.id).await.as_deref(),
        Some("/falcon/specs")
    );
    let mut root = setup_root(&app).await;
    // Asked once: the decision is cached.
    assert_eq!(root.get("/falcon/specs").await.status, StatusCode::OK);
    assert_eq!(root.get("/falcon/specs").await.status, StatusCode::OK);
    let before = follow_jobs(ctx).await;
    let mut kept = ctx
        .roles
        .permissions_of("anonymous")
        .await
        .expect("permissions");
    kept.retain(|permission| permission != "term.view_published");
    corlith_kernel::governance::save_grants(
        ctx,
        &Actor::testing_operator(),
        std::collections::BTreeMap::from([("anonymous".to_owned(), kept)]),
        false,
        &[],
    )
    .await
    .expect("revoked");
    let answer = root.get("/falcon/specs").await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
    assert!(answer.location().is_none());
    // Queued just after the change's commit, from what the change recorded with it
    // (twenty-fourth review Q1).
    until(
        "N1: the change that hid the title queued no regeneration",
        || async { follow_jobs(ctx).await > before },
    )
    .await;
}

/// N7 and the follow job's key (twenty-second review, missing test 6): a change made while the
/// follow job runs is never undone by it — a child renamed meanwhile keeps its new address —
/// and a change of the parent meanwhile is followed by the next job.
#[corlith_db::test]
async fn a_change_made_while_the_follow_job_runs_is_not_lost(db: Db) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let app = site(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{parents}/{title}", "").await;
    let parent = term(ctx, "Alpha", true, None).await;
    let child = term(ctx, "Child", true, Some(&parent)).await;
    assert_eq!(
        alias(ctx, "term", child.id).await.as_deref(),
        Some("/alpha/child")
    );
    // A generate handler holds the follow job's next run of the child until told.
    let armed = Arc::new(AtomicBool::new(false));
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    {
        let (armed, entered, release) = (armed.clone(), entered.clone(), release.clone());
        let id = child.id.to_string();
        ctx.hooks.register(
            "path_alias.term.generate",
            "probe",
            0,
            handler_fn(move |payload: Value| {
                let (armed, entered, release, id) =
                    (armed.clone(), entered.clone(), release.clone(), id.clone());
                async move {
                    if payload["id"] == json!(id) && armed.swap(false, Ordering::SeqCst) {
                        entered.notify_one();
                        release.notified().await;
                    }
                    Ok(payload)
                }
            }),
        );
    }
    let held = |armed: &Arc<AtomicBool>| armed.store(true, Ordering::SeqCst);
    // The child renamed while the job (computed from the old title) is held.
    held(&armed);
    resave(ctx, parent.id, "Beta", true).await;
    tokio::time::timeout(Duration::from_secs(20), entered.notified())
        .await
        .expect("the follow job reached the child");
    resave(ctx, child.id, "Kid", true).await;
    assert_eq!(
        alias(ctx, "term", child.id).await.as_deref(),
        Some("/beta/kid")
    );
    release.notify_one();
    until("the follow job finished", || async {
        unfinished_follows(ctx).await == 0
    })
    .await;
    assert_eq!(
        alias(ctx, "term", child.id).await.as_deref(),
        Some("/beta/kid"),
        "N7: the follow job wrote an address from before the child's rename"
    );
    // The parent renamed while the job is held: the next job follows it.
    held(&armed);
    resave(ctx, parent.id, "Gamma", true).await;
    tokio::time::timeout(Duration::from_secs(20), entered.notified())
        .await
        .expect("the follow job reached the child");
    resave(ctx, parent.id, "Delta", true).await;
    release.notify_one();
    eventually(ctx, child.id, "/delta/kid").await;
    until("every follow job finished", || async {
        unfinished_follows(ctx).await == 0
    })
    .await;
    assert_eq!(
        alias(ctx, "term", child.id).await.as_deref(),
        Some("/delta/kid")
    );
}

/// N9: a language whose URL prefix a listing's page held when the site started (the language
/// stored behind the gate's back) is left without its claim; a redirect under that prefix is
/// still refused.
#[corlith_db::test]
async fn a_language_prefix_lost_at_startup_still_refuses_redirects(db: Db) {
    let first = app(db.clone()).await;
    let ctx = first.context();
    let listing: corlith_listing::Listing = serde_json::from_value(json!({
        "name": "news",
        "label": "News",
        "entity_type": "content",
        "subtypes": ["article"],
        "page_size": 2,
        "sort": [{ "by": "title" }],
        "page": { "path": "/fr", "title": "News" },
    }))
    .expect("a listing");
    corlith_kernel::listings::save(ctx, &Actor::testing_operator(), listing, true)
        .await
        .expect("listing");
    // French added behind the gate's back (as before languages claimed their prefixes).
    let mut settings = ctx.languages.settings().await.expect("languages");
    settings.languages.push(corlith_kernel::language::Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: corlith_kernel::language::Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    ctx.config
        .set(
            "language.settings",
            &serde_json::to_value(&settings).expect("json"),
        )
        .await
        .expect("stored behind the gate's back");
    // Another instance starts: it adopts the stored listings' and languages' claims.
    let second = app(db).await;
    let ctx = second.context();
    let refused =
        paths::save_redirect(ctx, &Actor::testing_operator(), None, "/fr/old", "/x", 301).await;
    assert!(
        refused.is_err(),
        "N9: a redirect under a language's prefix was stored"
    );
    drop(first);
}

/// N5 (the address stored before sources existed): a term's generated alias whose sources are
/// unknown answers like an unknown path, and an instance that starts regenerates it.
#[corlith_db::test]
async fn an_address_with_unknown_sources_is_hidden_until_regenerated(db: Db) {
    use corlith_db::sea_query::{Expr, ExprTrait, Query};
    let first = site(db.clone()).await;
    let ctx = first.context();
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{parents}/{title}", "").await;
    let falcon = term(ctx, "Falcon", true, None).await;
    let specs = term(ctx, "Specs", true, Some(&falcon)).await;
    // What migration `0005_unknown_sources` leaves on a row stored before sources existed.
    ctx.db
        .execute(
            &Query::update()
                .table("path_aliases")
                .value("sources", "unknown")
                .and_where(Expr::col("entity_id").eq(specs.id))
                .to_owned(),
        )
        .await
        .expect("written behind the store's back");
    let mut early = visitor(&first).await;
    let answer = early.get("/falcon/specs").await;
    assert_eq!(
        answer.status,
        StatusCode::NOT_FOUND,
        "N5: an address whose sources are unknown answered"
    );
    let second = site(db).await;
    let ctx = second.context();
    until("the address is regenerated", || async {
        ctx.paths
            .store()
            .alias_of("term", specs.id, corlith_paths::NO_LANGUAGE)
            .await
            .expect("read")
            .is_some_and(|alias| alias.sources == [falcon.id])
    })
    .await;
    let mut later = visitor(&second).await;
    assert_eq!(later.get("/falcon/specs").await.status, StatusCode::OK);
    drop(first);
}

/// N11: a second request to regenerate while one is queued or running leaves its progress
/// alone.
#[corlith_db::test]
async fn a_second_regeneration_request_keeps_the_progress(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    paths::enqueue_regenerate(ctx, &Actor::testing_operator(), "", "")
        .await
        .expect("queued");
    let status = paths::regenerate_status(ctx).await.expect("status");
    assert_eq!(
        status.as_ref().map(|s| s["state"].clone()),
        Some(json!("queued"))
    );
    // What the running job records.
    let running = json!({
        "state": "running", "entity_type": null, "subtype": null, "total": 10, "done": 4,
        "changed": 1, "started_at": null, "finished_at": null, "error": null,
    });
    ctx.kv
        .namespace(name("paths"))
        .set("regenerate", &running)
        .await
        .expect("progress");
    paths::enqueue_regenerate(ctx, &Actor::testing_operator(), "", "")
        .await
        .expect("deduplicated");
    assert_eq!(
        paths::regenerate_status(ctx).await.expect("status"),
        Some(running),
        "N11: a second request overwrote the progress"
    );
}

/// L7 (twenty-second review, missing test 9): the item form's "add to menu" links only what
/// its author may view — an editor who may change an item but, by an access handler, not view
/// it places no link.
#[corlith_db::test]
async fn attack_the_forms_menu_placement_links_only_what_its_author_may_view(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let item = article(ctx, "Hidden from pat", true, None).await;
    role(
        ctx,
        "placer",
        &[
            "admin.access",
            "content.article.edit_any",
            "content.view_published",
            "menus.administer",
        ],
    )
    .await;
    let pat = user(ctx, "pat", &["placer"]).await;
    // Nobody but administrators may view it (the access handler names no account: it is told
    // the asker's class only).
    {
        let id = json!(item.id.to_string());
        ctx.hooks.register(
            "entity.content.article.access",
            "probe",
            0,
            handler_fn(move |payload: Value| {
                let id = id.clone();
                async move {
                    let hidden = payload["operation"] == json!("view")
                        && payload["principal_class"] != json!("administrator")
                        && payload["entity"]["id"] == id;
                    Ok(if hidden {
                        json!({ "allowed": false })
                    } else {
                        payload
                    })
                }
            }),
        );
    }
    let pat_principal = ctx
        .access
        .principal_for(Some(pat.id))
        .await
        .expect("principal");
    let stored = ctx.entities.get_raw(item.id).await.expect("stored");
    let target = corlith_kernel::Target::entity(&stored);
    assert!(
        ctx.entity_access
            .allows(&pat_principal, corlith_kernel::Operation::Update, &target)
            .await
            .expect("decided")
    );
    assert!(
        !ctx.entity_access
            .allows(&pat_principal, corlith_kernel::Operation::View, &target)
            .await
            .expect("decided")
    );
    let mut client = login(&app, "pat").await;
    let response = send(
        &mut client,
        Method::PUT,
        &format!("/admin/content/content/{}", item.id),
        json!({
            "title": "Hidden from pat", "published": true, "fields": { "body": "Body text" },
            "revision_id": stored.revision_id,
            "menu": { "menu": "main", "parent": null, "title": "Hidden from pat" },
        }),
        &format!("/admin/content/content/{}/edit", item.id),
    )
    .await;
    let main = ctx.paths.menu("main").await.expect("menu");
    let linked = serde_json::to_string(&main.links).expect("json");
    assert!(
        !linked.contains(&item.id.to_string()),
        "L7: a link to an item its author may not view was added ({})",
        response.status
    );
}

// ---------------------------------------------------------------------------------------
// Twenty-third review (`docs/security/reviews/2026-12-17-twenty-third-review.md`)
// ---------------------------------------------------------------------------------------

/// Whether an audit record lists `path` among the addresses the redirect cap pushed out.
async fn eviction_audited(ctx: &AppContext, path: &str) -> bool {
    let audit = corlith_kernel::governance::audit_log(
        ctx,
        &corlith_kernel::governance::AuditQuery {
            action: Some("paths.".to_owned()),
            limit: 500,
            ..Default::default()
        },
    )
    .await
    .expect("audit");
    audit.entries.iter().any(|entry| {
        entry.summary["evicted"]
            .as_array()
            .is_some_and(|evicted| evicted.iter().any(|old| old == &json!(path)))
    })
}

/// The actor (kind, account id) of the audit record of `path`'s eviction, if there is one.
async fn eviction_actor(ctx: &AppContext, path: &str) -> Option<(String, Option<String>)> {
    let audit = corlith_kernel::governance::audit_log(
        ctx,
        &corlith_kernel::governance::AuditQuery {
            action: Some("paths.alias.evict".to_owned()),
            limit: 500,
            ..Default::default()
        },
    )
    .await
    .expect("audit");
    audit
        .entries
        .into_iter()
        .find(|entry| {
            entry.summary["evicted"]
                .as_array()
                .is_some_and(|evicted| evicted.iter().any(|old| old == &json!(path)))
        })
        .map(|entry| (entry.actor_kind, entry.actor_id))
}

/// Attack (P3): an address pushed out of an item's history by the redirect cap is free for
/// anyone to take, so pushing it out is audited whoever's write did it — the item's own saves
/// (the after-save handler), the item form, the alias editor and a regeneration — not only the
/// follow job. The record is written after the write's commit from what the write recorded with
/// it (twenty-fourth review Q2), so it is waited for.
#[corlith_db::test]
async fn attack_every_address_the_cap_pushes_out_is_audited(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(ctx, "content", "article", "{title}", "").await;
    pattern(ctx, "term", "topics", "{title}", "").await;
    let kept = ctx
        .paths
        .settings()
        .await
        .expect("settings")
        .redirects_per_item;
    // The item's own renames.
    let item = article(ctx, "Saved 0", true, None).await;
    for index in 1..=kept + 1 {
        rename_article(ctx, item.id, &format!("Saved {index}")).await;
    }
    until(
        "P3: a rename of the item pushed out its address unaudited",
        || async { eviction_audited(ctx, "/saved-0").await },
    )
    .await;
    // The item form, a manual address each time.
    let mut root = setup_root(&app).await;
    let tag = term(ctx, "Formed", true, None).await;
    for index in 1..=kept + 1 {
        let response = edit_term(
            &mut root,
            ctx,
            tag.id,
            "Formed",
            json!({ "path": { "alias": format!("/formed-{index}"), "manual": true } }),
        )
        .await;
        assert!(response.status.is_redirection(), "{}", response.text());
    }
    until(
        "P3: the item form pushed out an address unaudited",
        || async { eviction_audited(ctx, "/formed").await },
    )
    .await;
    // R3 (twenty-fifth review): audited as the account whose save pushed it out, not as the
    // system; the item's own saves made by no account (here: the entity service) as the system.
    let root_id = ctx
        .users
        .find_by_username("root")
        .await
        .expect("read")
        .expect("root")
        .id;
    assert_eq!(
        eviction_actor(ctx, "/formed").await,
        Some(("user".to_owned(), Some(root_id.to_string()))),
        "R3: the item form's eviction was not audited as the account that saved"
    );
    assert_eq!(
        eviction_actor(ctx, "/saved-0").await,
        Some(("system".to_owned(), None))
    );
    // An account's own saves of the item (the after-save handler) are audited as its.
    let root = ctx
        .access
        .principal_for(Some(root_id))
        .await
        .expect("principal");
    let renamed = article(ctx, "Renamed 0", true, None).await;
    for index in 1..=kept + 1 {
        let stored = ctx.entities.get_raw(renamed.id).await.expect("stored");
        ctx.entity_access
            .update(
                &root,
                renamed.id,
                stored.revision_id,
                corlith_kernel::EntityEdit {
                    title: format!("Renamed {index}"),
                    published: true,
                    fields: stored.fields.clone(),
                },
            )
            .await
            .expect("renamed");
    }
    until(
        "P3: an account's rename pushed out an address unaudited",
        || async { eviction_audited(ctx, "/renamed-0").await },
    )
    .await;
    assert_eq!(
        eviction_actor(ctx, "/renamed-0").await,
        Some(("user".to_owned(), Some(root_id.to_string()))),
        "R3: an account's save was audited as the system"
    );
    // The alias editor.
    let edited = term(ctx, "Edited", true, None).await;
    for index in 1..=kept + 1 {
        paths::set_alias(
            ctx,
            &Actor::testing_operator(),
            stored_alias_id(ctx, "term", edited.id).await,
            &format!("/edited-{index}"),
        )
        .await
        .expect("set");
    }
    until(
        "P3: the alias editor pushed out an address unaudited",
        || async { eviction_audited(ctx, "/edited").await },
    )
    .await;
    // A regeneration under a new pattern.
    let moved = article(ctx, "Moved 0", true, None).await;
    for index in 1..kept {
        rename_article(ctx, moved.id, &format!("Moved {index}")).await;
    }
    rename_article(ctx, moved.id, "Moved").await;
    pattern(ctx, "content", "article", "library/{title}", "").await;
    paths::enqueue_regenerate(ctx, &Actor::testing_operator(), "content", "article")
        .await
        .expect("queued");
    until("the regeneration moved the item", || async {
        alias(ctx, "content", moved.id).await.as_deref() == Some("/library/moved")
    })
    .await;
    until("the regeneration finished", || async {
        paths::regenerate_status(ctx)
            .await
            .expect("status")
            .is_some_and(|status| status["state"] == json!("done"))
    })
    .await;
    until(
        "P3: a regeneration pushed out an address unaudited",
        || async { eviction_audited(ctx, "/moved-0").await },
    )
    .await;
}

/// Every audit record `client` is shown on the audit page with `query` (every page of it), and
/// the total the page reports.
async fn audit_pages(client: &mut TestClient, query: &str) -> (Vec<Value>, u64) {
    let mut entries = Vec::new();
    let mut offset = 0;
    loop {
        let listed = page(
            client,
            &format!("/admin/audit?{query}&offset={offset}"),
            "Admin/Audit/Index",
        )
        .await;
        let items = listed.props["entries"]["items"]
            .as_array()
            .expect("entries")
            .clone();
        let total = listed.props["entries"]["total"].as_u64().expect("total");
        offset += items.len();
        let done = items.is_empty() || offset as u64 >= total;
        entries.extend(items);
        if done {
            return (entries, total);
        }
    }
}

/// Record a manual redirect from an embargoed item's old address, an address the redirect cap
/// pushes out of an item's history and a menu link to a path: one record of each family that
/// carries addresses.
async fn address_records(ctx: &AppContext) {
    topics(ctx).await;
    pattern(ctx, "content", "article", "{title}", "").await;
    // A manual redirect from an embargoed item's old address.
    paths::save_redirect(
        ctx,
        &Actor::testing_operator(),
        None,
        "/acquisition-of-falcon-corp",
        "/",
        301,
    )
    .await
    .expect("redirect");
    // An address the redirect cap pushes out of an item's history.
    let kept = ctx
        .paths
        .settings()
        .await
        .expect("settings")
        .redirects_per_item;
    let item = article(ctx, "Falcon merger 0", true, None).await;
    for index in 1..=kept + 1 {
        rename_article(ctx, item.id, &format!("Falcon merger {index}")).await;
    }
    until("the eviction was audited", || async {
        eviction_audited(ctx, "/falcon-merger-0").await
    })
    .await;
    // A menu link to a path.
    paths::save_menu(
        ctx,
        &Actor::testing_operator(),
        "main",
        "Main",
        vec![link(
            "a",
            "Merger",
            LinkTarget::Path {
                path: "/falcon-menu-link".into(),
            },
        )],
    )
    .await
    .expect("menu");
}

/// Attack (twenty-sixth review S1): a reader of the audit log who administers neither addresses
/// nor redirects (nor menus) learns no address from it — not a manual redirect's source, not an
/// address the redirect cap pushed out, not a menu link's path — by any column, and cannot find
/// a record by searching for one (no answer through the count or the paging either).
#[corlith_db::test]
async fn attack_an_auditor_finds_no_address_by_any_column_or_search(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    role(ctx, "auditor", &["admin.access", "audit.view"]).await;
    user(ctx, "auditor", &["auditor"]).await;
    address_records(ctx).await;
    let secrets = [
        "/acquisition-of-falcon-corp",
        "/falcon-merger-0",
        "/falcon-menu-link",
    ];

    // Control: an administrator reads and finds them.
    let mut root = setup_root(&app).await;
    let (listed, _) = audit_pages(&mut root, "action=").await;
    let shown = serde_json::to_string(&listed).expect("json");
    for secret in secrets {
        assert!(shown.contains(secret), "the administrator reads {secret}");
    }
    let (found, total) = audit_pages(&mut root, "q=acquisition-of-falcon").await;
    assert!(
        total >= 1 && !found.is_empty(),
        "the administrator finds it"
    );

    let mut auditor = login(&app, "auditor").await;
    let (listed, total) = audit_pages(&mut auditor, "action=").await;
    assert_eq!(listed.len() as u64, total);
    let shown = serde_json::to_string(&listed).expect("json");
    for secret in secrets {
        assert!(
            !shown.contains(secret),
            "S1: an auditor without address rights read {secret}"
        );
    }
    for family in ["paths.", "redirect.", "menu."] {
        let (listed, _) = audit_pages(&mut auditor, &format!("action={family}")).await;
        assert!(!listed.is_empty(), "the {family} records are still listed");
        for entry in listed {
            assert_eq!(entry["target"], json!(""), "S1: {entry}");
            assert_eq!(entry["summary"], Value::Null, "S1: {entry}");
            assert_eq!(entry["redacted"], json!(true), "T7: {entry}");
        }
    }
    for secret in secrets
        .into_iter()
        .chain(["acquisition-of-falcon", "falcon", "/", "main"])
    {
        for family in ["", "redirect.", "paths.", "menu."] {
            let (found, total) =
                audit_pages(&mut auditor, &format!("action={family}&q={secret}")).await;
            let found: Vec<&Value> = found
                .iter()
                .filter(|entry| {
                    ["paths.", "redirect.", "menu."].iter().any(|hidden| {
                        entry["action"]
                            .as_str()
                            .is_some_and(|action| action.starts_with(hidden))
                    })
                })
                .collect();
            assert!(
                found.is_empty(),
                "S1: a search for {secret} found an address record: {found:?}"
            );
            if !family.is_empty() {
                assert_eq!(
                    total, 0,
                    "S1: a search for {secret} counted {family} records"
                );
            }
        }
    }
}

/// Write an audit record under `action`, an action no release classifies (as one written under a
/// name since retired would be), straight into the table.
async fn unclassified_record(db: &Db, action: &str, target: &str) {
    use corlith_db::sea_query::Query;
    db.execute(
        &Query::insert()
            .into_table(corlith_kernel::governance::AUDIT_TABLE)
            .columns([
                "id",
                "at",
                "source",
                "actor_kind",
                "actor_name",
                "action",
                "target_kind",
                "target",
                "summary",
            ])
            .values([
                Uuid::now_v7().into(),
                corlith_db::Timestamp::now().into(),
                "system".into(),
                "system".into(),
                "system".into(),
                action.into(),
                "alias".into(),
                target.into(),
                json!({ "path": target }).into(),
            ])
            .expect("values")
            .to_owned(),
    )
    .await
    .expect("written");
}

/// Attack (twenty-seventh review T1 and its missing tests 1 and 2): what each reader of the
/// audit log reads of each family that carries addresses, and of a record whose action no
/// release classifies — for `audit.view` alone, with `paths.administer`, with
/// `redirects.administer` and with `menus.administer`. A reader reads a record's target and
/// summary, and finds it by searching for its target, exactly when the record's action admits
/// the reader; otherwise the record is listed, marked redacted, with neither. An unclassified
/// action is hidden from everyone but those who administer addresses: the rule fails closed.
#[corlith_db::test]
async fn attack_each_reader_reads_exactly_the_address_records_it_administers(db: Db) {
    let app = site(db.clone()).await;
    let ctx = app.context();
    let readers: [(&str, &[&str]); 4] = [
        ("auditor", &[]),
        ("path_auditor", &["paths.administer"]),
        ("redirect_auditor", &["redirects.administer"]),
        ("menu_auditor", &["menus.administer"]),
    ];
    for (name, extra) in readers {
        let mut permissions = vec!["admin.access", "audit.view"];
        permissions.extend_from_slice(extra);
        role(ctx, name, &permissions).await;
        user(ctx, name, &[name]).await;
    }
    address_records(ctx).await;
    unclassified_record(&db, "alias.legacy_move", "/legacy-falcon-path").await;
    // Each family, a secret only its records carry (in their target, which the search looks
    // into, or only in their summary, which it does not), and who reads it.
    let families: [(&str, &str, bool, &[&str]); 4] = [
        (
            "redirect.",
            "/acquisition-of-falcon-corp",
            true,
            &["path_auditor", "redirect_auditor"],
        ),
        (
            "paths.",
            "/falcon-merger-0",
            false,
            &["path_auditor", "redirect_auditor"],
        ),
        (
            "menu.",
            "/falcon-menu-link",
            false,
            &["path_auditor", "redirect_auditor", "menu_auditor"],
        ),
        ("alias.", "/legacy-falcon-path", true, &["path_auditor"]),
    ];
    for (reader, _) in readers {
        let mut client = login(&app, reader).await;
        let (everything, total) = audit_pages(&mut client, "action=").await;
        assert_eq!(everything.len() as u64, total, "{reader}");
        for (family, secret, in_target, admitted) in families {
            let admitted = admitted.contains(&reader);
            let records: Vec<&Value> = everything
                .iter()
                .filter(|entry| {
                    entry["action"]
                        .as_str()
                        .is_some_and(|action| action.starts_with(family))
                })
                .collect();
            assert!(!records.is_empty(), "{reader}: {family} records are listed");
            for entry in &records {
                assert_eq!(
                    entry["redacted"],
                    json!(!admitted),
                    "T1: {reader} and {family}: {entry}"
                );
                if !admitted {
                    assert_eq!(entry["target"], json!(""), "T1: {reader}: {entry}");
                    assert_eq!(entry["summary"], Value::Null, "T1: {reader}: {entry}");
                }
            }
            let shown = serde_json::to_string(&records).expect("json");
            assert_eq!(
                shown.contains(secret),
                admitted,
                "T1: {reader} reading {secret} of {family} records"
            );
            let (found, _) = audit_pages(&mut client, &format!("q={secret}")).await;
            let found_family = found.iter().any(|entry| {
                entry["action"]
                    .as_str()
                    .is_some_and(|action| action.starts_with(family))
            });
            assert_eq!(
                found_family,
                admitted && in_target,
                "T1: {reader} searching for {secret} found {family} records: {found:?}"
            );
            // `alias.` is no family the page filters by.
            if !admitted && family != "alias." {
                let (_, total) =
                    audit_pages(&mut client, &format!("action={family}&q={secret}")).await;
                assert_eq!(
                    total, 0,
                    "T1: {reader} counted {family} records searching for {secret}"
                );
            }
        }
    }
}

/// Attack (twenty-eighth review U1, U2): a menu link's translated title, and a private file's
/// name, reach only the readers who read them elsewhere — the menu's readers (those who
/// administer addresses, redirects or menus), and those who administer files — never every
/// holder of `audit.view`, whether through the record of the menu's translation, the records
/// of the file's upload and deletion, or a search.
#[corlith_db::test]
async fn attack_an_auditor_reads_no_translated_menu_title_and_no_private_file_name(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    admin(ctx).await;
    french(ctx).await;
    let readers: [(&str, &[&str]); 4] = [
        ("auditor", &[]),
        ("path_auditor", &["paths.administer"]),
        ("menu_auditor", &["menus.administer"]),
        ("file_auditor", &["media.administer"]),
    ];
    for (name, extra) in readers {
        let mut permissions = vec!["admin.access", "audit.view"];
        permissions.extend_from_slice(extra);
        role(ctx, name, &permissions).await;
        user(ctx, name, &[name]).await;
    }
    paths::save_menu(
        ctx,
        &Actor::testing_operator(),
        "main",
        "Main",
        vec![link(
            "a",
            "Acquisition of Falcon Corp",
            LinkTarget::Path {
                path: "/news".into(),
            },
        )],
    )
    .await
    .expect("menu");
    let mut texts = std::collections::BTreeMap::new();
    texts.insert(
        "links.a.title".to_owned(),
        "Rachat de Falcon Corp".to_owned(),
    );
    corlith_kernel::language::configuration::save(
        ctx,
        &Actor::testing_operator(),
        "fr",
        "menu.main",
        texts,
    )
    .await
    .expect("translated");
    let root = root_principal(ctx).await;
    let file = ctx
        .media
        .upload(
            ctx,
            &root,
            &Actor::principal(&root),
            None,
            corlith_kernel::media::NewUpload {
                filename: "falcon-corp-term-sheet.txt".to_owned(),
                declared_type: None,
                visibility: corlith_media::Visibility::Private,
            },
            b"term sheet".as_slice(),
        )
        .await
        .expect("uploaded");
    ctx.media
        .delete(ctx, &root, &Actor::principal(&root), file.id)
        .await
        .expect("deleted");
    // Each secret, the records that carry it, and who reads it.
    let secrets: [(&str, &str, &[&str]); 3] = [
        (
            "Rachat de Falcon Corp",
            "menu.translation.update",
            &["path_auditor", "menu_auditor"],
        ),
        (
            "Acquisition of Falcon Corp",
            "menu.",
            &["path_auditor", "menu_auditor"],
        ),
        ("falcon-corp-term-sheet", "media.", &["file_auditor"]),
    ];
    for (reader, _) in readers {
        let mut client = login(&app, reader).await;
        let (everything, total) = audit_pages(&mut client, "action=").await;
        assert_eq!(everything.len() as u64, total, "{reader}");
        let shown = serde_json::to_string(&everything).expect("json");
        for (secret, family, admitted) in secrets {
            let admitted = admitted.contains(&reader);
            assert_eq!(
                shown.contains(secret),
                admitted,
                "U1/U2: {reader} reading {secret}"
            );
            let records: Vec<&Value> = everything
                .iter()
                .filter(|entry| {
                    entry["action"]
                        .as_str()
                        .is_some_and(|action| action.starts_with(family))
                })
                .collect();
            assert!(!records.is_empty(), "{reader}: {family} records are listed");
            for entry in records {
                assert_eq!(entry["redacted"], json!(!admitted), "{reader}: {entry}");
            }
            // The translation's target names the menu's document: found only by its readers.
            let (found, _) = audit_pages(&mut client, "q=config_translation.fr.menu").await;
            assert_eq!(
                found
                    .iter()
                    .any(|entry| entry["action"] == json!("menu.translation.update")),
                ["path_auditor", "menu_auditor"].contains(&reader),
                "U1: {reader} found the menu's translation by its target"
            );
        }
    }
}

/// Attack (twenty-sixth review S3): a plugin's save made inside an account's save — its handler
/// of the account's item saves another item through the plugin host — pushes addresses out of
/// that other item's history. The audit record names the plugin, never the account (whose
/// operation it ran within is noted as such); the account's own save is still the account's.
#[corlith_db::test]
async fn attack_a_plugins_save_inside_an_accounts_save_is_not_audited_as_the_account(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    admin(ctx).await;
    pattern(ctx, "content", "article", "{title}", "").await;
    let kept = ctx
        .paths
        .settings()
        .await
        .expect("settings")
        .redirects_per_item;
    let pushed = article(ctx, "Pushed 0", true, None).await;
    let trigger = article(ctx, "Trigger 0", true, None).await;
    let host = corlith_kernel::KernelHost::with_access(
        ctx.entities.clone(),
        ctx.config.clone(),
        ctx.kv.clone(),
        Some(ctx.entity_access.clone()),
    );
    let pushed_id = pushed.id;
    ctx.hooks.register(
        "entity.content.article.saved",
        "probe",
        0,
        handler_fn(move |payload: Value| {
            let host = std::sync::Arc::clone(&host);
            async move {
                use corlith_plugin::host::Host as _;
                if let Some(index) = payload["title"]
                    .as_str()
                    .and_then(|title| title.strip_prefix("Trigger "))
                    .filter(|index| *index != "0")
                {
                    host.entity_save(
                        &name("probe"),
                        &name("content"),
                        json!({ "id": pushed_id.to_string(), "title": format!("Pushed {index}") }),
                    )
                    .await?;
                }
                Ok(json!({}))
            }
        }),
    );
    let root = root_principal(ctx).await;
    for index in 1..=kept + 1 {
        let stored = ctx.entities.get_raw(trigger.id).await.expect("stored");
        ctx.entity_access
            .update(
                &root,
                trigger.id,
                stored.revision_id,
                corlith_kernel::EntityEdit {
                    title: format!("Trigger {index}"),
                    published: true,
                    fields: stored.fields.clone(),
                },
            )
            .await
            .expect("saved");
    }
    assert_eq!(
        alias(ctx, "content", pushed_id).await.as_deref(),
        Some(format!("/pushed-{}", kept + 1).as_str()),
        "the plugin's saves renamed the other item"
    );
    until("the plugin's eviction was audited", || async {
        eviction_audited(ctx, "/pushed-0").await
    })
    .await;
    until("the account's eviction was audited", || async {
        eviction_audited(ctx, "/trigger-0").await
    })
    .await;
    let root_id = root.user_id().expect("an account").to_string();
    let (kind, _) = eviction_actor(ctx, "/pushed-0").await.expect("audited");
    assert_eq!(
        kind, "plugin",
        "S3: a plugin's save inside an account's save was audited as {kind}"
    );
    let audit = corlith_kernel::governance::audit_log(
        ctx,
        &corlith_kernel::governance::AuditQuery {
            action: Some("paths.alias.evict".to_owned()),
            limit: 500,
            ..Default::default()
        },
    )
    .await
    .expect("audit");
    let record = audit
        .entries
        .iter()
        .find(|entry| entry.summary["evicted"].to_string().contains("/pushed-0"))
        .expect("the record");
    assert_eq!(record.summary["by_plugin"], json!("probe"));
    assert_eq!(record.summary["by"], Value::Null);
    assert_eq!(record.summary["within"], json!(root_id));
    assert_eq!(
        eviction_actor(ctx, "/trigger-0").await,
        Some(("user".to_owned(), Some(root_id))),
        "the account's own save is the account's"
    );
}

/// Attack (P4a): the "already in line" decision made outside the path write lock. A writer
/// that computed `/beta` holds the lock while the term is saved back to "Alpha"; the save's own
/// handler, which reads `/alpha` as current, must wait for that writer and bring the alias back
/// in line, not return early and leave `/beta` on a term titled "Alpha".
#[corlith_db::test]
async fn attack_an_alias_already_in_line_is_decided_under_the_lock(db: Db) {
    use corlith_paths::store::{self, AliasRequest};
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{title}", "").await;
    let alpha = term(ctx, "Alpha", true, None).await;
    assert_eq!(
        alias(ctx, "term", alpha.id).await.as_deref(),
        Some("/alpha")
    );
    // A writer that computed `/beta` from a "Beta" revision, holding the lock (it passed its
    // check of what it read) while the term is saved as "Alpha" again.
    let mut held = ctx.paths.store().db().begin_write().await.expect("begin");
    store::lock_writes(&mut held).await.expect("locked");
    store::assign_alias(
        &mut held,
        &AliasRequest {
            entity_type: "term".to_owned(),
            entity_id: alpha.id,
            language: corlith_paths::NO_LANGUAGE.to_owned(),
            path: "/beta".to_owned(),
            manual: false,
            sources: Vec::new(),
            leave_redirect: true,
            displace: false,
            keep_redirects: 5,
        },
    )
    .await
    .expect("written");
    // The save's handler reads `/alpha` as current: the held writer has not committed.
    let back = {
        let ctx = ctx.clone();
        tokio::spawn(async move { resave(&ctx, alpha.id, "Alpha", true).await })
    };
    tokio::time::sleep(Duration::from_millis(700)).await;
    held.commit().await.expect("the held writer commits");
    back.await.expect("saved back");
    let stored = ctx
        .paths
        .store()
        .alias_of("term", alpha.id, corlith_paths::NO_LANGUAGE)
        .await
        .expect("read")
        .expect("an alias");
    assert_eq!(
        stored.path, "/alpha",
        "P4: a term titled Alpha was left at the held writer's address"
    );
}

/// Attack (P4b): a translation's alias written while its item is unpublished. The translation's
/// writer computed its address while the item was published and is held; meanwhile the item is
/// unpublished. Its write must see that the item changed (the item is part of what it read) and
/// claim nothing.
#[corlith_db::test]
async fn attack_a_translation_alias_is_not_written_past_its_items_unpublishing(db: Db) {
    use corlith_kernel::language::translation;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let app = app(db).await;
    let ctx = app.context();
    french(ctx).await;
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{title}", "").await;
    admin(ctx).await;
    let root = root_principal(ctx).await;
    pattern(ctx, "content", "article", "{title}", "").await;
    // A content item: its translations' addresses name no parent, so the item is read only by
    // the check whether it holds them back.
    let acme = article(ctx, "Acme", true, None).await;
    let french_version = translation::add(ctx, &root, acme.id, "fr", None, edit("Acme FR", true))
        .await
        .expect("translated");
    let in_french = || async {
        ctx.paths
            .store()
            .alias_of("content", acme.id, "fr")
            .await
            .expect("alias")
            .map(|alias| alias.path)
    };
    assert_eq!(in_french().await.as_deref(), Some("/acme-fr"));
    let armed = Arc::new(AtomicBool::new(false));
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    {
        let (armed, entered, release) = (armed.clone(), entered.clone(), release.clone());
        let id = json!(french_version.id.to_string());
        ctx.hooks.register(
            "path_alias.content.generate",
            "probe",
            0,
            handler_fn(move |payload: Value| {
                let (armed, entered, release, id) =
                    (armed.clone(), entered.clone(), release.clone(), id.clone());
                async move {
                    if payload["id"] == id && armed.swap(false, Ordering::SeqCst) {
                        entered.notify_one();
                        release.notified().await;
                    }
                    Ok(payload)
                }
            }),
        );
    }
    armed.store(true, Ordering::SeqCst);
    let renamed = {
        let (ctx, root) = (ctx.clone(), root.clone());
        let (id, revision) = (french_version.id, french_version.revision_id);
        tokio::spawn(async move {
            translation::save(
                &ctx,
                &root,
                id,
                revision,
                edit("Rachat secret", true),
                false,
            )
            .await
        })
    };
    tokio::time::timeout(Duration::from_secs(20), entered.notified())
        .await
        .expect("the translation's writer computed its address");
    resave(ctx, acme.id, "Acme", false).await;
    release.notify_one();
    renamed.await.expect("joined").expect("saved");
    assert_eq!(
        in_french().await.as_deref(),
        Some("/acme-fr"),
        "P4: a translation of an unpublished item claimed an address"
    );
    let public = term(ctx, "Rachat secret", true, None).await;
    assert_eq!(
        alias(ctx, "term", public.id).await.as_deref(),
        Some("/rachat-secret")
    );
}

/// Attack (P5): an editor of an ancestor saving it again and again without changing anything a
/// descendant's address names, while the follow job runs. Every descendant still ends in line:
/// such a save does not make the job's writes give up.
#[corlith_db::test]
async fn attack_an_ancestors_idle_saves_stop_no_follow_write(db: Db) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    let app = site(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{parents}/{title}", "").await;
    let falcon = term(ctx, "Falcon", true, None).await;
    let specs = term(ctx, "Specs", true, Some(&falcon)).await;
    assert_eq!(
        alias(ctx, "term", specs.id).await.as_deref(),
        Some("/falcon/specs")
    );
    // Each time the job computes the child's address, the parent is saved unchanged before the
    // write (what an editor's scripted saves do in that window).
    let armed = Arc::new(AtomicBool::new(false));
    let saves = Arc::new(AtomicU64::new(0));
    {
        let (armed, saves, weak) = (armed.clone(), saves.clone(), ctx.downgrade());
        let (child, parent) = (json!(specs.id.to_string()), falcon.id);
        ctx.hooks.register(
            "path_alias.term.generate",
            "probe",
            0,
            handler_fn(move |payload: Value| {
                let (armed, saves, weak, child) =
                    (armed.clone(), saves.clone(), weak.clone(), child.clone());
                async move {
                    if payload["id"] == child
                        && armed.load(Ordering::SeqCst)
                        && saves.fetch_add(1, Ordering::SeqCst) < 20
                        && let Some(ctx) = weak.upgrade()
                    {
                        let stored = ctx.entities.get_raw(parent).await.expect("parent");
                        let mut data = EntityData::new(stored.title.clone()).published(true);
                        data.fields = stored.fields.clone();
                        ctx.entities
                            .update(parent, stored.revision_id, data, RevisionMeta::default())
                            .await
                            .expect("saved unchanged");
                    }
                    Ok(payload)
                }
            }),
        );
    }
    armed.store(true, Ordering::SeqCst);
    resave(ctx, falcon.id, "Hawk", true).await;
    until("every follow job finished", || async {
        unfinished_follows(ctx).await == 0
    })
    .await;
    armed.store(false, Ordering::SeqCst);
    assert!(saves.load(Ordering::SeqCst) > 0, "the probe ran");
    assert_eq!(
        alias(ctx, "term", specs.id).await.as_deref(),
        Some("/hawk/specs"),
        "P5: the ancestor's idle saves left the child out of line"
    );
}

/// P7: redirects that answer nobody — stale ones (a source hidden) and those whose sources are
/// unknown (paths migration `0005_unknown_sources`) — have an end: they record no use while
/// they answer like an unknown path, so the audited prune of unused automatic redirects
/// removes them, and their paths are free again.
#[corlith_db::test]
async fn redirects_that_answer_nobody_are_pruned(db: Db) {
    use corlith_db::sea_query::{Expr, ExprTrait, Query};
    let app = site(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{parents}/{title}", "").await;
    let falcon = term(ctx, "Falcon", true, None).await;
    let specs = term(ctx, "Specs", true, Some(&falcon)).await;
    resave(ctx, specs.id, "Spec sheet", true).await;
    resave(ctx, specs.id, "Specification", true).await;
    // `/falcon/specs`: unknown sources, as the migration leaves them; `/falcon/spec-sheet`:
    // stale once the parent is hidden.
    ctx.db
        .execute(
            &Query::update()
                .table("path_redirects")
                .value("sources", "unknown")
                .and_where(Expr::col("source").eq("/falcon/specs"))
                .to_owned(),
        )
        .await
        .expect("written behind the store's back");
    resave(ctx, falcon.id, "Falcon", false).await;
    eventually(ctx, specs.id, "/specification").await;
    let mut visitor = visitor(&app).await;
    for path in ["/falcon/specs", "/falcon/spec-sheet"] {
        for _ in 0..3 {
            assert_eq!(visitor.get(path).await.status, StatusCode::NOT_FOUND);
        }
    }
    ctx.paths.flush_hits().await.expect("hits flushed");
    // Made two days ago; no use recorded since.
    ctx.db
        .execute(
            &Query::update()
                .table("path_redirects")
                .value(
                    "created_at",
                    corlith_db::Timestamp::saturating(
                        chrono::Utc::now() - chrono::TimeDelta::days(2),
                    ),
                )
                .to_owned(),
        )
        .await
        .expect("aged");
    let pruned = paths::prune_redirects(ctx, &Actor::testing_operator(), 1)
        .await
        .expect("pruned");
    assert!(pruned >= 2, "{pruned}");
    let left = redirects_naming(ctx, "/falcon/").await;
    assert!(left.is_empty(), "P7: {left:?}");
    // Twenty-fourth review Q7: the paths the prune freed are in its audit record.
    let audit = corlith_kernel::governance::audit_log(
        ctx,
        &corlith_kernel::governance::AuditQuery {
            action: Some("redirect.prune".to_owned()),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .expect("audit");
    let listed: Vec<Value> = audit
        .entries
        .iter()
        .flat_map(|entry| {
            entry.summary["pruned"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .collect();
    for path in ["/falcon/specs", "/falcon/spec-sheet"] {
        assert!(
            listed.contains(&json!(path)),
            "Q7: the prune freed {path} without recording it ({listed:?})"
        );
    }
}

/// Attack (P8): an alias whose sources are unknown and whose term is unpublished cannot be
/// regenerated, so every start of every instance queued a whole-set walk for it again. Once
/// a run has looked at it, it is held (still answering like an unknown path) and no start
/// queues it again; published, it gets its address back.
#[corlith_db::test]
async fn an_unknown_address_held_back_is_not_queued_at_every_start(db: Db) {
    use corlith_db::sea_query::{Expr, ExprTrait, Query};
    let first = site(db.clone()).await;
    let ctx = first.context();
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{parents}/{title}", "").await;
    let falcon = term(ctx, "Falcon", true, None).await;
    let specs = term(ctx, "Specs", true, Some(&falcon)).await;
    resave(ctx, specs.id, "Specs", false).await;
    ctx.db
        .execute(
            &Query::update()
                .table("path_aliases")
                .value("sources", "unknown")
                .and_where(Expr::col("entity_id").eq(specs.id))
                .to_owned(),
        )
        .await
        .expect("written behind the store's back");
    let second = site(db.clone()).await;
    let ctx = second.context();
    until("the startup's walk finished", || async {
        follow_jobs(ctx).await > 0 && unfinished_follows(ctx).await == 0
    })
    .await;
    let after_second = follow_jobs(ctx).await;
    let third = site(db).await;
    let ctx = third.context();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        follow_jobs(ctx).await,
        after_second,
        "P8: a start queued the walk again for an address nobody can regenerate"
    );
    let mut visitor = visitor(&third).await;
    assert_eq!(
        visitor.get("/falcon/specs").await.status,
        StatusCode::NOT_FOUND
    );
    resave(ctx, specs.id, "Specs", true).await;
    let stored = ctx
        .paths
        .store()
        .alias_of("term", specs.id, corlith_paths::NO_LANGUAGE)
        .await
        .expect("read")
        .expect("an alias");
    assert_eq!(
        (stored.path.as_str(), stored.sources.clone()),
        ("/falcon/specs", vec![falcon.id])
    );
    drop((first, second));
}

/// Attack (P12): a manual alias at another path keeps every source it cannot tell it no longer
/// names — a segment edited around the title, a source renamed since — and drops only those
/// that share no word with it.
#[corlith_db::test]
async fn attack_a_manual_alias_keeps_every_source_it_may_still_name(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{parents}/{title}", "").await;
    let falcon = term(ctx, "Project Falcon", true, None).await;
    let specs = term(ctx, "Specs", true, Some(&falcon)).await;
    let notes = term(ctx, "Notes", true, Some(&falcon)).await;
    let plans = term(ctx, "Plans", true, Some(&falcon)).await;
    let sources = |id: Uuid| async move {
        ctx.paths
            .store()
            .alias_of("term", id, corlith_paths::NO_LANGUAGE)
            .await
            .expect("read")
            .expect("an alias")
            .sources
    };
    let set = |id: Uuid, path: &'static str| async move {
        paths::set_alias(
            ctx,
            &Actor::testing_operator(),
            stored_alias_id(ctx, "term", id).await,
            path,
        )
        .await
        .expect("set")
    };
    set(specs.id, "/project-falcon-v2/specs").await;
    assert_eq!(
        sources(specs.id).await,
        [falcon.id],
        "P12: a segment edited around the title"
    );
    set(notes.id, "/project-falcon/notes").await;
    resave(ctx, falcon.id, "Eagle", true).await;
    eventually(ctx, plans.id, "/eagle/plans").await;
    set(notes.id, "/project-falcon/notes-again").await;
    assert_eq!(
        sources(notes.id).await,
        [falcon.id],
        "P12: a source renamed since the manual alias was made"
    );
    set(plans.id, "/elsewhere").await;
    assert_eq!(sources(plans.id).await, Vec::<Uuid>::new());
}

// ---------------------------------------------------------------------------------------
// Twenty-fourth review (`docs/security/reviews/2026-12-17-twenty-fourth-review.md`)
// ---------------------------------------------------------------------------------------

/// How many follow-ups of address writes and gate changes wait to be carried out.
async fn waiting_follow_ups(ctx: &AppContext) -> i64 {
    use corlith_db::sea_query::{Expr, Func, Query};
    let (count,): (i64,) = ctx
        .db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col("id")))
                .from("path_follow_ups")
                .to_owned(),
        )
        .await
        .expect("count");
    count
}

/// Remove `permission` from the anonymous role through the gate.
async fn revoke_from_anonymous(ctx: &AppContext, permission: &str) -> corlith_core::Result<()> {
    let mut kept = ctx
        .roles
        .permissions_of("anonymous")
        .await
        .expect("permissions");
    kept.retain(|held| held != permission);
    corlith_kernel::governance::save_grants(
        ctx,
        &Actor::testing_operator(),
        std::collections::BTreeMap::from([("anonymous".to_owned(), kept)]),
        false,
        &[],
    )
    .await
}

/// Attack (Q1): an authority change that reduces what anyone may do — a role's permission
/// removed, a plugin publisher key revoked — is made whatever the job queue says: the paths
/// producer at its quota, or its row locked by another transaction. What follows it for the
/// addresses (the follow jobs of the term sets naming their parents) is recorded with the change
/// and carried out once the queue has room.
#[corlith_db::test]
async fn attack_a_revocation_is_made_whatever_the_job_queue_says(db: Db) {
    use corlith_db::sea_query::{Expr, ExprTrait, Query};
    let first = app_with(db.clone(), |builder| {
        builder.settings(|settings| settings.jobs.quotas.module_max_pending = 1)
    })
    .await;
    let ctx = first.context();
    // What the start's own gate changes recorded is carried out (no set names its parents yet).
    until("the start's follow-ups were carried out", || async {
        waiting_follow_ups(ctx).await == 0
    })
    .await;
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{parents}/{title}", "").await;
    let falcon = term(ctx, "Falcon", true, None).await;
    let specs = term(ctx, "Specs", true, Some(&falcon)).await;
    assert_eq!(
        alias(ctx, "term", specs.id).await.as_deref(),
        Some("/falcon/specs")
    );
    // The paths module's producer at its quota: a job of its own waits (no worker runs here).
    paths::enqueue_regenerate(ctx, &Actor::testing_operator(), "term", "topics")
        .await
        .expect("queued");
    let before = follow_jobs(ctx).await;
    revoke_from_anonymous(ctx, "term.view_published")
        .await
        .expect("Q1: a role's permission removal was refused because the job queue was full");
    let (_, key) = corlith_plugin::generate_keypair();
    corlith_kernel::governance::plugins::revoke_publisher_key(
        ctx,
        &Actor::testing_operator(),
        None,
        &key,
        "incident",
    )
    .await
    .expect("Q1: a publisher key revocation was refused because the job queue was full");
    // The job queue's producer rows locked by another transaction (SQLite has one writer at a
    // time: there, any open write transaction holds back the gate itself, whatever it locks).
    if db.dialect() != corlith_db::Dialect::Sqlite {
        let mut held = ctx.db.begin_write().await.expect("begin");
        let _: Vec<(String,)> = held
            .fetch_all(
                &Query::select()
                    .column("producer")
                    .from("job_producers")
                    .lock_exclusive()
                    .to_owned(),
            )
            .await
            .expect("locked");
        tokio::time::timeout(
            Duration::from_secs(5),
            revoke_from_anonymous(ctx, "content.view_published"),
        )
        .await
        .expect("Q1: a revocation waited for a lock of the job queue")
        .expect("revoked");
        held.rollback().await.expect("released");
    }
    assert_eq!(follow_jobs(ctx).await, before, "the queue had no room");
    assert!(
        waiting_follow_ups(ctx).await > 0,
        "Q1: the revocations recorded no follow-up for the addresses"
    );
    // Later: the queue has room again, and the next start carries the follow-up out.
    ctx.db
        .execute(
            &Query::update()
                .table("jobs")
                .value("state", "cancelled")
                .and_where(Expr::col("job_type").eq("paths.regenerate"))
                .to_owned(),
        )
        .await
        .expect("cancelled");
    let second = site(db).await;
    let ctx = second.context();
    until(
        "Q1: the recorded follow-up was never carried out",
        || async { waiting_follow_ups(ctx).await == 0 && follow_jobs(ctx).await > before },
    )
    .await;
    eventually(ctx, specs.id, "/specs").await;
    drop(first);
}

/// Q2: pushing an old address out of an item's history is not an authority change. A routed
/// item saved by the task that holds the authority gate (an import, an installer) is not made
/// to wait for the gate (it would wait for itself), and the addresses pushed out are still
/// audited, after the commit, from what was recorded with the write.
#[corlith_db::test]
async fn an_eviction_waits_for_no_gate_and_is_still_audited(db: Db) {
    let sqlite = db.dialect() == corlith_db::Dialect::Sqlite;
    let app = app(db).await;
    let ctx = app.context();
    pattern(ctx, "content", "article", "{title}", "").await;
    let kept = ctx
        .paths
        .settings()
        .await
        .expect("settings")
        .redirects_per_item;
    let item = article(ctx, "Held 0", true, None).await;
    for index in 1..=kept {
        rename_article(ctx, item.id, &format!("Held {index}")).await;
    }
    assert!(!eviction_audited(ctx, "/held-0").await);
    let gate = ctx.governance.lock().await.expect("the gate");
    if !sqlite {
        // SQLite has one writer at a time: there the gate's open transaction holds back every
        // other write, so the save is made once the gate is released.
        tokio::time::timeout(
            Duration::from_secs(10),
            rename_article(ctx, item.id, "Held last"),
        )
        .await
        .expect("Q2: a save made while the gate was held waited for the gate");
    }
    drop(gate);
    if sqlite {
        rename_article(ctx, item.id, "Held last").await;
    }
    until("Q2: the address pushed out was never audited", || async {
        eviction_audited(ctx, "/held-0").await
    })
    .await;
}

/// Attack (Q4): an ancestor hidden from visitors by an access hook reading a field that is not
/// its title, publication, parent or language. Saved with only that field changed, its
/// descendants' addresses are made again without its title; and a write computed before the
/// change (the follow job held while it was made) is not made from what it read.
#[corlith_db::test]
async fn attack_an_ancestor_hidden_by_any_field_is_not_named(db: Db) {
    use corlith_kernel::terms::POSITION_FIELD;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let app = site(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{parents}/{title}", "").await;
    // A term at position 99 is under embargo: nobody may view it.
    ctx.hooks.register(
        "entity.term.access",
        "embargo",
        0,
        handler_fn(|payload: Value| async move {
            let embargoed = payload["operation"] == json!("view")
                && payload["entity"]["fields"][POSITION_FIELD] == json!(99);
            Ok(json!({ "allowed": !embargoed }))
        }),
    );
    let embargo = |id: Uuid| async move {
        let stored = ctx.entities.get_raw(id).await.expect("stored");
        let mut data = EntityData::new(stored.title.clone()).published(stored.status);
        data.fields = stored.fields.clone();
        data.fields.insert(POSITION_FIELD.to_owned(), json!(99));
        ctx.entities
            .update(id, stored.revision_id, data, RevisionMeta::default())
            .await
            .expect("saved");
    };
    // Saved with only the field the hook reads changed.
    let falcon = term(ctx, "Falcon", true, None).await;
    let specs = term(ctx, "Specs", true, Some(&falcon)).await;
    assert_eq!(
        alias(ctx, "term", specs.id).await.as_deref(),
        Some("/falcon/specs")
    );
    embargo(falcon.id).await;
    until(
        "Q4: a descendant still names an ancestor hidden by a field",
        || async { alias(ctx, "term", specs.id).await.as_deref() == Some("/specs") },
    )
    .await;
    // A follow job held after it computed a descendant's address while the ancestor is hidden.
    let eagle = term(ctx, "Eagle", true, None).await;
    let plans = term(ctx, "Plans", true, Some(&eagle)).await;
    let armed = Arc::new(AtomicBool::new(false));
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    {
        let (armed, entered, release) = (armed.clone(), entered.clone(), release.clone());
        let id = json!(plans.id.to_string());
        ctx.hooks.register(
            "path_alias.term.generate",
            "probe",
            0,
            handler_fn(move |payload: Value| {
                let (armed, entered, release, id) =
                    (armed.clone(), entered.clone(), release.clone(), id.clone());
                async move {
                    if payload["id"] == id && armed.swap(false, Ordering::SeqCst) {
                        entered.notify_one();
                        release.notified().await;
                    }
                    Ok(payload)
                }
            }),
        );
    }
    armed.store(true, Ordering::SeqCst);
    resave(ctx, eagle.id, "Hawk", true).await;
    tokio::time::timeout(Duration::from_secs(20), entered.notified())
        .await
        .expect("the follow job computed the descendant's address");
    embargo(eagle.id).await;
    release.notify_one();
    until("every follow job finished", || async {
        unfinished_follows(ctx).await == 0
    })
    .await;
    assert_eq!(
        alias(ctx, "term", plans.id).await.as_deref(),
        Some("/plans")
    );
    assert!(
        redirects_naming(ctx, "/hawk").await.is_empty(),
        "Q4: an address computed before its ancestor was hidden was written"
    );
}

/// Attack (Q5): a manual alias keeps a source its path still names in another form — its title
/// joined to the next segment, its initials, or spelled with the other transliteration setting
/// than the one its address was cleaned with — failing closed.
#[corlith_db::test]
async fn attack_a_manual_alias_keeps_a_source_named_in_another_form(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    pattern(ctx, "term", "topics", "{parents}/{title}", "").await;
    let sources = |id: Uuid| async move {
        ctx.paths
            .store()
            .alias_of("term", id, corlith_paths::NO_LANGUAGE)
            .await
            .expect("read")
            .expect("an alias")
            .sources
    };
    let set = |id: Uuid, path: String| async move {
        paths::set_alias(
            ctx,
            &Actor::testing_operator(),
            stored_alias_id(ctx, "term", id).await,
            &path,
        )
        .await
        .expect("set")
    };
    let falcon = term(ctx, "Falcon", true, None).await;
    let specs = term(ctx, "Specs", true, Some(&falcon)).await;
    set(specs.id, "/falconspecs".into()).await;
    assert_eq!(sources(specs.id).await, [falcon.id], "Q5: joined words");
    let project = term(ctx, "Project Falcon", true, None).await;
    let notes = term(ctx, "Notes", true, Some(&project)).await;
    set(notes.id, "/pfn".into()).await;
    assert_eq!(sources(notes.id).await, [project.id], "Q5: initials");
    // Cleaned without transliteration, then the setting turned on and the source renamed.
    let mut settings = ctx.paths.settings().await.expect("settings");
    settings.transliterate = false;
    paths::save_settings(ctx, &Actor::testing_operator(), settings.clone())
        .await
        .expect("saved");
    let accented = term(ctx, "Fálcon", true, None).await;
    let plans = term(ctx, "Plans", true, Some(&accented)).await;
    // Made manual where it is: it keeps its sources.
    let made = alias(ctx, "term", plans.id).await.expect("an alias");
    set(plans.id, made).await;
    settings.transliterate = true;
    paths::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("saved");
    resave(ctx, accented.id, "Osprey", true).await;
    set(plans.id, "/falcon-records".into()).await;
    assert_eq!(
        sources(plans.id).await,
        [accented.id],
        "Q5: the other transliteration"
    );
}

/// Attack (twenty-ninth review V1): a holder of `audit.view` alone learns from the log neither
/// the review stage an item was moved to, nor when an embargo lifts, nor a token's name — none
/// of which the feature's own pages show them (an item's stage and schedules are shown to
/// whoever may view it unpublished, a token to its owner and to token administrators). The
/// records stay listed, open to every auditor for the stage and schedule, to token
/// administrators for the token.
#[corlith_db::test]
async fn attack_an_auditor_reads_no_stage_no_embargo_time_and_no_token_name(db: Db) {
    use corlith_kernel::editorial::schedule::{self, Action};
    let app = site(db).await;
    let ctx = app.context();
    let root_user = admin(ctx).await;
    role(ctx, "auditor", &["admin.access", "audit.view"]).await;
    user(ctx, "auditor", &["auditor"]).await;
    role(
        ctx,
        "token_auditor",
        &["admin.access", "audit.view", "api.tokens.administer"],
    )
    .await;
    user(ctx, "token_auditor", &["token_auditor"]).await;
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            corlith_entity::Subtype::new(name("content"), name("report"), "Report"),
        )
        .await
        .expect("subtype");
    let set: corlith_kernel::stages::StageSet = serde_json::from_value(json!({
        "name": "legal", "label": "Legal",
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "quarantined_by_counsel", "label": "Quarantined" },
            { "name": "published", "label": "Published", "live": true },
        ],
        "start": "draft",
        "moves": [{ "name": "hold", "label": "Hold", "from": ["draft"],
                    "to": "quarantined_by_counsel" }],
        "subtypes": ["report"],
    }))
    .expect("set");
    corlith_kernel::stages::config::save(ctx, &Actor::testing_operator(), set, true)
        .await
        .expect("stage set");
    // An item, moved by root into the stage.
    let mut root = login(&app, "root").await;
    let created = send(
        &mut root,
        Method::POST,
        "/admin/content/content/new/report",
        json!({ "title": "Merger memo", "published": false, "fields": {}, "entry_form": "default" }),
        "/admin/content/content/new/report",
    )
    .await;
    assert!(created.status.is_redirection(), "{}", created.text());
    let item = ctx
        .entities
        .storage()
        .query(&corlith_entity::EntityQuery::new(name("content")).title_contains("Merger memo"))
        .await
        .expect("query")
        .items
        .pop()
        .expect("created");
    let edit = format!("/admin/content/content/{}/edit", item.id);
    let form = page(&mut root, &edit, "Admin/Content/Form").await;
    let latest = form.props["stages"]["latest_revision_id"].clone();
    let moved = send(
        &mut root,
        Method::POST,
        &format!("/admin/content/content/{}/moves", item.id),
        json!({ "move": "hold", "version": "latest", "revision_id": latest }),
        &edit,
    )
    .await;
    assert!(moved.status.is_redirection(), "{}", moved.text());
    // An embargo: an unpublished article scheduled to publish at a time of its own.
    let principal = root_principal(ctx).await;
    let embargoed = article(ctx, "Quarterly results", false, Some(&root_user)).await;
    schedule::set(
        ctx,
        &principal,
        &Actor::principal(&principal),
        &name("content"),
        embargoed.id,
        Action::Publish,
        Some(
            chrono::DateTime::parse_from_rfc3339("2031-03-14T09:26:53Z")
                .expect("time")
                .to_utc(),
        ),
        Some(embargoed.revision_id),
    )
    .await
    .expect("scheduled");
    // A token whose name its creator chose.
    corlith_kernel::governance::api_tokens::create(
        ctx,
        &Actor::testing_operator(),
        corlith_kernel::governance::api_tokens::NewToken {
            owner: root_user.id,
            name: "Falcon acquisition bot".to_owned(),
            scopes: None,
            expires_in_days: None,
        },
    )
    .await
    .expect("token");
    for (reader, reads_tokens) in [("auditor", false), ("token_auditor", true)] {
        let mut client = login(&app, reader).await;
        let (everything, _) = audit_pages(&mut client, "action=").await;
        let of = |family: &str| -> Vec<&Value> {
            everything
                .iter()
                .filter(|entry| {
                    entry["action"]
                        .as_str()
                        .is_some_and(|action| action.starts_with(family))
                })
                .collect()
        };
        let content = of("content.");
        assert!(
            content
                .iter()
                .any(|e| e["action"] == json!("content.stage.move")),
            "{reader}: the move is listed"
        );
        assert!(
            content
                .iter()
                .any(|e| e["action"] == json!("content.schedule.set")),
            "{reader}: the schedule is listed"
        );
        let shown = serde_json::to_string(&content).expect("json");
        for secret in [
            "quarantined_by_counsel",
            "Quarantined",
            "hold",
            "2031-03-14",
        ] {
            assert!(
                !shown.contains(secret),
                "V1: {reader} reads {secret} in {shown}"
            );
        }
        for entry in &content {
            assert_eq!(entry["redacted"], json!(false), "{reader}: {entry}");
        }
        let tokens = of("api.token.");
        assert!(!tokens.is_empty(), "{reader}: the token's record is listed");
        assert_eq!(
            serde_json::to_string(&tokens)
                .expect("json")
                .contains("Falcon acquisition bot"),
            reads_tokens,
            "V1: {reader} reading the token's name"
        );
        for entry in &tokens {
            assert_eq!(entry["redacted"], json!(!reads_tokens), "{reader}: {entry}");
        }
    }
}

/// Twenty-ninth review V3: records of a menu's and of the placements' translation written
/// before the twenty-eighth review's U1 — under `config.translation.update`, the action every
/// auditor reads, a name the chain keeps — are read, listed and searched as the records written
/// today are: by the readers of their original only. A record of an overlay every auditor reads
/// stays open.
#[corlith_db::test]
async fn attack_older_translation_records_are_hidden_as_newer_ones_are(db: Db) {
    use corlith_db::sea_query::Query;
    let app = site(db.clone()).await;
    let ctx = app.context();
    admin(ctx).await;
    let readers: [(&str, &[&str]); 4] = [
        ("auditor", &[]),
        ("path_auditor", &["paths.administer"]),
        ("menu_auditor", &["menus.administer"]),
        ("placement_auditor", &["placements.administer"]),
    ];
    for (name, extra) in readers {
        let mut permissions = vec!["admin.access", "audit.view"];
        permissions.extend_from_slice(extra);
        role(ctx, name, &permissions).await;
        user(ctx, name, &[name]).await;
    }
    // Three rows as the release before U1 wrote them (outside the chain: the read rule does
    // not depend on it).
    let rows = [
        ("config_translation.fr.menu.main", "Rachat de Falcon Corp"),
        (
            "config_translation.fr.theme.placements",
            "Texte réservé aux membres",
        ),
        ("config_translation.fr.listing.news", "Actualités publiques"),
    ];
    for (target, text) in rows {
        // Written as the release before U1 did, with the test's own handle (the application's
        // writes the log only through the gate).
        db.execute(
            &Query::insert()
                .into_table(corlith_kernel::governance::AUDIT_TABLE)
                .columns([
                    "id",
                    "at",
                    "source",
                    "actor_kind",
                    "actor_name",
                    "action",
                    "target_kind",
                    "target",
                    "summary",
                ])
                .values([
                    Uuid::now_v7().into(),
                    corlith_db::Timestamp::now().into(),
                    "admin".into(),
                    "operator".into(),
                    "operator".into(),
                    "config.translation.update".into(),
                    "config".into(),
                    target.into(),
                    json!({ "before": null, "after": { "texts": { "x": text } } }).into(),
                ])
                .expect("values")
                .to_owned(),
        )
        .await
        .expect("an older record");
    }
    let secrets: [(&str, &str, &[&str]); 3] = [
        (
            "Rachat de Falcon Corp",
            "config_translation.fr.menu",
            &["path_auditor", "menu_auditor"],
        ),
        (
            "Texte réservé aux membres",
            "config_translation.fr.theme",
            &["path_auditor", "placement_auditor"],
        ),
        (
            "Actualités publiques",
            "config_translation.fr.listing",
            &[
                "auditor",
                "path_auditor",
                "menu_auditor",
                "placement_auditor",
            ],
        ),
    ];
    for (reader, _) in readers {
        let mut client = login(&app, reader).await;
        let (everything, _) = audit_pages(&mut client, "action=").await;
        let older: Vec<&Value> = everything
            .iter()
            .filter(|entry| entry["action"] == json!("config.translation.update"))
            .collect();
        assert_eq!(older.len(), 3, "{reader}: every older record is listed");
        let shown = serde_json::to_string(&older).expect("json");
        for (secret, target, admitted) in secrets {
            let admitted = admitted.contains(&reader);
            assert_eq!(
                shown.contains(secret),
                admitted,
                "V3: {reader} reading {secret}"
            );
            assert_eq!(
                shown.contains(target),
                admitted,
                "V3: {reader} reading {target}"
            );
            let (found, total) = audit_pages(&mut client, &format!("q={target}")).await;
            assert_eq!(
                (found.len() as u64, total),
                if admitted { (1, 1) } else { (0, 0) },
                "V3: {reader} searching {target}: {found:?}"
            );
        }
    }
}
