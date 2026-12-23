//! Pieces in zones end to end: placements saved through the admin, resolved per page and per
//! viewer on the server, never shown to a viewer who may not see their content, never shared
//! through a cache between viewers that differ, and plugin pieces held to a markup-free shape.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_entity::{EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_http::testing::TestClient;
use corlith_kernel::governance::Actor;
use serde_json::{Value, json};

const URL: &str = "/admin/placements";

async fn save(client: &mut TestClient, placements: Value) -> corlith_http::testing::TestResponse {
    send(
        client,
        Method::PUT,
        URL,
        json!({ "placements": placements }),
        URL,
    )
    .await
}

/// The pieces of zone `zone` on `path` for `client` (`layout.zones`, or `theme.pieces` where a
/// page has no layout).
async fn pieces(client: &mut TestClient, path: &str, component: &str, zone: &str) -> Vec<Value> {
    let page = page(client, path, component).await;
    let zones = page
        .props
        .get("layout")
        .and_then(|layout| layout.get("zones"))
        .or_else(|| {
            page.props
                .get("theme")
                .and_then(|theme| theme.get("pieces"))
        })
        .cloned()
        .unwrap_or(Value::Null);
    zones
        .get(zone)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn ids(pieces: &[Value]) -> Vec<&str> {
    pieces
        .iter()
        .filter_map(|piece| piece["id"].as_str())
        .collect()
}

fn text(id: &str, zone: &str, body: &str, conditions: Value) -> Value {
    json!({ "id": id, "zone": zone, "title": "", "piece": { "kind": "text", "text": body }, "conditions": conditions })
}

#[corlith_db::test]
async fn pieces_follow_their_conditions_and_their_order(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "editor", &["admin.access", "content.view_published"]).await;
    user(ctx, "eddie", &["editor"]).await;
    let item = article(ctx, "Hello", true, None).await;
    // The listing piece shows a listing's first results (`corlith_kernel::listings`).
    corlith_kernel::listings::save(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        serde_json::from_value(json!({
            "name": "latest", "label": "Latest", "entity_type": "content", "subtypes": ["article"],
        }))
        .expect("a listing"),
        true,
    )
    .await
    .expect("listing");
    let mut root = login(&app, "root").await;
    let response = save(
        &mut root,
        json!([
            text("second", "feature", "Two", json!({})),
            text("home_only", "footer", "Front", json!({ "paths": ["/"] })),
            text("not_home", "footer", "Elsewhere", json!({ "paths": ["/"], "exclude_paths": true })),
            text("articles", "before_content", "About articles", json!({ "page_kinds": ["item"], "subtypes": ["article"] })),
            text("staff", "feature", "Staff notice", json!({ "roles": ["editor"] })),
            text("first", "feature", "One", json!({})),
            { "id": "off", "zone": "feature", "enabled": false, "piece": { "kind": "text", "text": "Off" } },
            { "id": "brand", "zone": "header", "piece": { "kind": "branding", "show_logo": false } },
            { "id": "foot_menu", "zone": "sidebar_end", "title": "More", "piece": { "kind": "menu", "menu": "footer" } },
            { "id": "soon", "zone": "after_content", "title": "Latest", "piece": { "kind": "listing", "listing": "latest", "limit": 3 } },
        ]),
    )
    .await;
    assert_redirect(&response, 303, URL);

    let mut visitor = visitor(&app).await;
    // Order is the order saved; disabled and role-restricted pieces are not there.
    assert_eq!(
        ids(&pieces(&mut visitor, "/", "Site/Home", "feature").await),
        ["second", "first"]
    );
    assert_eq!(
        ids(&pieces(&mut visitor, "/", "Site/Home", "footer").await),
        ["home_only"]
    );
    assert_eq!(
        ids(&pieces(&mut visitor, "/", "Site/Home", "header").await),
        ["brand"]
    );
    assert!(
        pieces(&mut visitor, "/", "Site/Home", "before_content")
            .await
            .is_empty()
    );
    // An empty menu shows no piece.
    assert!(
        pieces(&mut visitor, "/", "Site/Home", "sidebar_end")
            .await
            .is_empty()
    );
    let item_path = format!("/content/{}", item.id);
    assert_eq!(
        ids(&pieces(&mut visitor, &item_path, "Site/Entity", "before_content").await),
        ["articles"]
    );
    assert_eq!(
        ids(&pieces(&mut visitor, &item_path, "Site/Entity", "footer").await),
        ["not_home"]
    );
    let latest = pieces(&mut visitor, &item_path, "Site/Entity", "after_content").await;
    assert_eq!(latest[0]["kind"], json!("listing"));
    assert_eq!(latest[0]["items"][0]["title"], json!("Hello"));

    // A role condition: the editor sees the staff piece; visitors never do, before or after.
    let mut eddie = login(&app, "eddie").await;
    assert_eq!(
        ids(&pieces(&mut eddie, "/", "Site/Home", "feature").await),
        ["second", "staff", "first"]
    );
    assert_eq!(
        ids(&pieces(&mut visitor, "/", "Site/Home", "feature").await),
        ["second", "first"]
    );
    let mut fresh = visitor_client(&app).await;
    assert_eq!(
        ids(&pieces(&mut fresh, "/", "Site/Home", "feature").await),
        ["second", "first"]
    );

    // Sign-in and error pages carry their pieces with the theme.
    assert_eq!(
        ids(&pieces(&mut fresh, "/login", "Auth/Login", "feature").await),
        ["second", "first"]
    );
    let missing = fresh.inertia_get("/no-such-page").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(
        ids(missing.page().props["theme"]["pieces"]["footer"]
            .as_array()
            .expect("pieces")),
        ["not_home"]
    );

    // Audited.
    let audit = page(&mut root, "/admin/audit?action=theme.", "Admin/Audit/Index").await;
    assert!(
        audit.props["entries"]
            .to_string()
            .contains("theme.placements.update")
    );
}

async fn visitor_client(app: &corlith_kernel::App) -> TestClient {
    visitor(app).await
}

#[corlith_db::test]
async fn a_content_piece_shows_only_to_viewers_who_may_see_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("block"), name("basic"), "Basic piece")
                .with_field(FieldDefinition::new(name("body"), "Body", name("text"))),
        )
        .await
        .expect("subtype");
    let create = |title: &'static str, published: bool, body: &'static str| {
        let ctx = ctx.clone();
        async move {
            ctx.entities
                .create(
                    NewEntity::new(
                        name("block"),
                        name("basic"),
                        EntityData::new(title)
                            .published(published)
                            .field("body", json!(body)),
                    ),
                    RevisionMeta::default(),
                )
                .await
                .expect("block created")
        }
    };
    let public = create("About us", true, "We make things.").await;
    let draft = create("Secret plans", false, "Launch on Friday.").await;
    let article = article(ctx, "Elsewhere", true, None).await;
    let mut root = login(&app, "root").await;
    // Only `block` items can be content pieces.
    let response = save(
        &mut root,
        json!([{ "id": "wrong", "zone": "feature", "piece": { "kind": "content", "item": article.id } }]),
    )
    .await;
    let errors = errors_after(&mut root, &response, URL).await;
    assert!(errors["placements.wrong.item"].is_string(), "{errors}");
    let response = save(
        &mut root,
        json!([
            { "id": "about", "zone": "feature", "piece": { "kind": "content", "item": public.id } },
            { "id": "plans", "zone": "feature", "piece": { "kind": "content", "item": draft.id } },
        ]),
    )
    .await;
    assert_redirect(&response, 303, URL);

    // Visitors hold no view permission of blocks: neither piece.
    let mut visitor = visitor(&app).await;
    assert!(
        pieces(&mut visitor, "/", "Site/Home", "feature")
            .await
            .is_empty()
    );
    // With `block.view_published`: the published one only, through its presentation.
    ctx.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "anonymous",
            "block.view_published",
        )
        .await
        .expect("granted");
    ctx.cache.invalidate_all().await.expect("cleared");
    let mut visitor = visitor_client(&app).await;
    let shown = pieces(&mut visitor, "/", "Site/Home", "feature").await;
    assert_eq!(ids(&shown), ["about"]);
    assert_eq!(shown[0]["item"]["title"], json!("About us"));
    assert!(shown[0]["display"].to_string().contains("We make things."));
    assert!(
        !shown
            .iter()
            .any(|piece| piece.to_string().contains("Launch on Friday"))
    );
    // The administrator sees both (may view unpublished blocks).
    assert_eq!(
        ids(&pieces(&mut root, "/", "Site/Home", "feature").await),
        ["about", "plans"]
    );
    // And the visitor still does not, from any cache.
    assert_eq!(
        ids(&pieces(&mut visitor, "/", "Site/Home", "feature").await),
        ["about"]
    );
}

#[corlith_db::test]
async fn placements_are_checked_and_need_their_permission(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "editor", &["admin.access"]).await;
    user(ctx, "eddie", &["editor"]).await;
    let mut root = login(&app, "root").await;
    let listed = page(&mut root, URL, "Admin/Placements/Index").await;
    assert_props(
        &listed,
        &[
            "placements",
            "zones",
            "site_theme",
            "menus",
            "term_sets",
            "content_types",
            "blocks",
            "roles",
            "languages",
            "plugin_pieces",
            "listings",
            "page_kinds",
            "limits",
        ],
    );
    assert_eq!(listed.props["zones"].as_array().expect("zones").len(), 9);
    for (body, field) in [
        (
            json!([{ "id": "m", "zone": "header", "piece": { "kind": "menu", "menu": "nope" } }]),
            "placements.m.menu",
        ),
        (
            json!([{ "id": "t", "zone": "header", "piece": { "kind": "terms", "set": "nope" } }]),
            "placements.t.set",
        ),
        (
            json!([{ "id": "p", "zone": "header", "piece": { "kind": "plugin", "plugin": "nope", "name": "x" } }]),
            "placements.p.plugin",
        ),
        (
            json!([{ "id": "l", "zone": "header", "piece": { "kind": "listing", "listing": "nope" } }]),
            "placements.l.listing",
        ),
        (
            json!([{ "id": "x", "zone": "header", "piece": { "kind": "text", "text": "a\u{0007}b" } }]),
            "placements.x.text",
        ),
        (
            json!([{ "id": "c", "zone": "header", "piece": { "kind": "text", "text": "x" }, "conditions": { "paths": ["javascript:alert(1)"] } }]),
            "placements.c.conditions.paths",
        ),
    ] {
        let response = save(&mut root, body.clone()).await;
        let errors = errors_after(&mut root, &response, URL).await;
        assert!(errors[field].is_string(), "{body}: {errors}");
    }
    // Shapes that are no placement at all (markup, unknown kinds and zones) are refused whole.
    for body in [
        json!([{ "id": "h", "zone": "header", "piece": { "kind": "html", "html": "<script>alert(1)</script>" } }]),
        json!([{ "id": "h", "zone": "content", "piece": { "kind": "branding" } }]),
        json!([{ "id": "h", "zone": "header", "piece": { "kind": "branding" }, "class": "x" }]),
    ] {
        let response = save(&mut root, body.clone()).await;
        assert!(
            response.status.is_redirection() || response.status.is_client_error(),
            "{body}"
        );
    }
    assert!(
        corlith_kernel::themes::placements::stored(ctx)
            .await
            .expect("stored")
            .placements
            .is_empty()
    );
    // Without `placements.administer`: forbidden.
    let mut eddie = login(&app, "eddie").await;
    assert_eq!(eddie.inertia_get(URL).await.status, StatusCode::FORBIDDEN);
    let response = save(&mut eddie, json!([])).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
}

mod plugin_pieces {
    use super::*;
    use corlith_plugin::{Package, generate_keypair};

    fn hostile_package(key: &ed25519_dalek::SigningKey) -> Vec<u8> {
        let manifest = "id = \"hostile\"\nname = \"Hostile\"\nversion = \"0.1.0\"\napi_version = \"0.3\"\n\
                        capabilities = [\"kv\", \"page:pieces\"]\n[[hooks]]\nname = \"hostile.piece\"\n";
        let wasm = corlith_plugin::testing::example_guest("hostile")
            .unwrap_or_else(|error| panic!("{error}"));
        let mut package = Package::new(manifest.as_bytes().to_vec(), wasm).expect("package");
        package.sign(key);
        package.to_archive().expect("archive")
    }

    #[corlith_db::test]
    async fn plugin_piece_replies_are_held_to_a_markup_free_shape(db: Db) {
        let (key, public) = generate_keypair();
        let app = app_with(db, move |builder| {
            builder.settings(|s| s.plugins.trusted_keys = vec![public])
        })
        .await;
        let ctx = app.context();
        admin(ctx).await;
        let installed = corlith_kernel::governance::plugins::install(
            ctx,
            &Actor::testing_operator(),
            &hostile_package(&key),
        )
        .await
        .expect("installed");
        let review = ctx.plugins.review(&installed.id).await.expect("review");
        corlith_kernel::governance::plugins::enable(
            ctx,
            &Actor::testing_operator(),
            None,
            &installed.id,
            ["kv", "page:pieces"]
                .map(|c| c.parse().expect("capability"))
                .into_iter()
                .collect(),
            &review.consent_sha256,
            &[],
        )
        .await
        .expect("enabled");
        let mut root = login(&app, "root").await;
        let piece = |id: &str, name: &str| json!({ "id": id, "zone": "feature", "piece": { "kind": "plugin", "plugin": "hostile", "name": name } });
        let response = save(
            &mut root,
            json!([
                piece("good", "valid"),
                piece("markup", "markup"),
                piece("script", "script_link"),
                piece("extra", "extra"),
                piece("echo", "anything")
            ]),
        )
        .await;
        assert_redirect(&response, 303, URL);
        let mut visitor = visitor(&app).await;
        let shown = pieces(&mut visitor, "/", "Site/Home", "feature").await;
        assert_eq!(ids(&shown), ["good"], "{shown:?}");
        assert_eq!(
            shown[0]["items"],
            json!([{ "text": "Spring fair", "href": "/events/fair" }, { "text": "No link", "href": null }])
        );
        assert!(
            !serde_json::to_string(&shown)
                .expect("json")
                .contains("onerror")
        );
    }
}

/// The site's languages: English (the site language) and French under `/fr`.
async fn bilingual(ctx: &corlith_kernel::AppContext) {
    let mut settings = corlith_kernel::language::LanguageSettings::default();
    settings.languages.push(corlith_kernel::language::Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: corlith_kernel::language::Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    corlith_kernel::language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("languages saved");
}

fn edit(title: &str, fields: Value) -> corlith_kernel::EntityEdit {
    let Value::Object(fields) = fields else {
        panic!("an object")
    };
    corlith_kernel::EntityEdit {
        title: title.to_owned(),
        published: true,
        fields,
    }
}

/// A language condition is the request's language, and an anonymous visitor's cached pieces of
/// one language are never served for another (the same path, either order, either page kind).
#[corlith_db::test]
async fn pieces_follow_the_request_language_and_never_cross_languages(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    bilingual(ctx).await;
    let mut root = login(&app, "root").await;
    let response = save(
        &mut root,
        json!([
            text("everywhere", "feature", "All", json!({})),
            text(
                "french",
                "feature",
                "Bienvenue",
                json!({ "languages": ["fr"] })
            ),
            text(
                "english",
                "feature",
                "Welcome",
                json!({ "languages": ["en"] })
            ),
            text(
                "signin_fr",
                "footer",
                "Connexion",
                json!({ "paths": ["/login"], "languages": ["fr"] })
            ),
        ]),
    )
    .await;
    assert_redirect(&response, 303, URL);

    let mut visitor = visitor(&app).await;
    // English first: cached for `/` in English.
    assert_eq!(
        ids(&pieces(&mut visitor, "/", "Site/Home", "feature").await),
        ["everywhere", "english"]
    );
    // The same page in French is not served the English pieces.
    assert_eq!(
        ids(&pieces(&mut visitor, "/fr", "Site/Home", "feature").await),
        ["everywhere", "french"]
    );
    // And back: English again, from any cache.
    assert_eq!(
        ids(&pieces(&mut visitor, "/", "Site/Home", "feature").await),
        ["everywhere", "english"]
    );
    let mut fresh = visitor_client(&app).await;
    assert_eq!(
        ids(&pieces(&mut fresh, "/fr/", "Site/Home", "feature").await),
        ["everywhere", "french"]
    );
    // Sign-in pages (pieces with the theme): the path condition sees the address without the
    // language's prefix, the language condition the prefix's language.
    assert!(ids(&pieces(&mut visitor, "/login", "Auth/Login", "footer").await).is_empty());
    assert_eq!(
        ids(&pieces(&mut visitor, "/fr/login", "Auth/Login", "footer").await),
        ["signin_fr"]
    );
    assert!(ids(&pieces(&mut visitor, "/login", "Auth/Login", "footer").await).is_empty());
    // The admin has no theme under a language's prefix either.
    let admin_page = page(&mut root, "/fr/admin", "Admin/Dashboard").await;
    assert!(
        admin_page.props.get("theme").is_none(),
        "the admin has no theme: {:?}",
        admin_page.props.get("theme")
    );
}

/// Content, term and menu pieces show the version the viewer sees in the page's language (its
/// translation, else the original) and link with that language's addresses.
#[corlith_db::test]
async fn content_term_and_menu_pieces_show_the_viewers_language(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let user = admin(ctx).await;
    bilingual(ctx).await;
    let principal = ctx
        .access
        .principal_for(Some(user.id))
        .await
        .expect("principal");
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("block"), name("basic"), "Basic piece").with_field(
                FieldDefinition::new(name("body"), "Body", name("text")).per_language(true),
            ),
        )
        .await
        .expect("subtype");
    let about = ctx
        .entities
        .create(
            NewEntity::new(
                name("block"),
                name("basic"),
                EntityData::new("About us")
                    .published(true)
                    .field("body", json!("We make things.")),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("block created");
    corlith_kernel::language::translation::add(
        ctx,
        &principal,
        about.id,
        "fr",
        None,
        edit("À propos", json!({ "body": "Nous fabriquons des choses." })),
    )
    .await
    .expect("block translated");
    // Only in English: shown in its original language on French pages.
    let english_only = ctx
        .entities
        .create(
            NewEntity::new(
                name("block"),
                name("basic"),
                EntityData::new("Opening hours")
                    .published(true)
                    .field("body", json!("Nine to five.")),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("block created");
    corlith_kernel::terms::create_set(
        ctx,
        &Actor::testing_operator(),
        name("topics"),
        "Topics",
        "",
    )
    .await
    .expect("set");
    let weather = ctx
        .entity_access
        .create(
            &principal,
            name("term"),
            name("topics"),
            edit("Weather", json!({})),
        )
        .await
        .expect("term");
    corlith_kernel::language::translation::add(
        ctx,
        &principal,
        weather.id,
        "fr",
        None,
        edit("Météo", json!({})),
    )
    .await
    .expect("term translated");
    let story = article(ctx, "News", true, None).await;
    corlith_kernel::language::translation::add(
        ctx,
        &principal,
        story.id,
        "fr",
        None,
        edit("Nouvelles", json!({})),
    )
    .await
    .expect("article translated");
    corlith_kernel::paths::save_menu(
        ctx,
        &Actor::testing_operator(),
        "footer",
        "Footer",
        vec![corlith_paths::menu::MenuLink {
            id: "news".into(),
            title: String::new(),
            target: corlith_paths::menu::LinkTarget::Item { id: story.id },
            position: 0,
            enabled: true,
            children: vec![],
        }],
    )
    .await
    .expect("menu");
    ctx.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "anonymous",
            "block.view_published",
        )
        .await
        .expect("granted");
    let mut root = login(&app, "root").await;
    let response = save(
        &mut root,
        json!([
            { "id": "about", "zone": "feature", "piece": { "kind": "content", "item": about.id } },
            { "id": "hours", "zone": "feature", "piece": { "kind": "content", "item": english_only.id } },
            { "id": "topics", "zone": "feature", "piece": { "kind": "terms", "set": "topics", "limit": 5 } },
            { "id": "links", "zone": "feature", "piece": { "kind": "menu", "menu": "footer" } },
        ]),
    )
    .await;
    assert_redirect(&response, 303, URL);

    for viewer in ["visitor", "root"] {
        let mut client = if viewer == "root" {
            login(&app, "root").await
        } else {
            visitor(&app).await
        };
        for round in 0..2 {
            let english = pieces(&mut client, "/", "Site/Home", "feature").await;
            assert_eq!(
                ids(&english),
                ["about", "hours", "topics", "links"],
                "{viewer}"
            );
            assert_eq!(english[0]["item"]["title"], json!("About us"));
            assert!(
                english[0]["display"]
                    .to_string()
                    .contains("We make things.")
            );
            assert_eq!(english[2]["terms"][0]["title"], json!("Weather"));
            assert_eq!(
                english[2]["terms"][0]["href"],
                json!(format!("/term/{}", weather.id))
            );
            assert_eq!(english[3]["links"][0]["title"], json!("News"));

            let french = pieces(&mut client, "/fr", "Site/Home", "feature").await;
            assert_eq!(
                ids(&french),
                ["about", "hours", "topics", "links"],
                "{viewer}"
            );
            assert_eq!(
                french[0]["item"]["title"],
                json!("À propos"),
                "{viewer} {round}"
            );
            assert_eq!(french[0]["item"]["language"], json!("fr"));
            let shown = french[0].to_string();
            assert!(
                shown.contains("Nous fabriquons des choses.") && !shown.contains("We make things."),
                "{shown}"
            );
            // No French version: the original, marked with its language.
            assert_eq!(french[1]["item"]["title"], json!("Opening hours"));
            assert_eq!(
                french[1]["item"]["language"],
                english[1]["item"]["language"]
            );
            assert_eq!(french[2]["terms"][0]["title"], json!("Météo"));
            assert_eq!(
                french[2]["terms"][0]["href"],
                json!(format!("/fr/term/{}", weather.id))
            );
            assert_eq!(french[3]["links"][0]["title"], json!("Nouvelles"));
            assert!(
                french[3]["links"][0]["href"]
                    .as_str()
                    .is_some_and(|href| href.starts_with("/fr/")),
                "{}",
                french[3]
            );
        }
    }
    // On the item's own French page its menu link is in the active trail.
    let mut visitor = visitor(&app).await;
    let french_story = format!("/fr/content/{}", story.id);
    let on_story = pieces(&mut visitor, &french_story, "Site/Entity", "feature").await;
    let links = &on_story[3]["links"][0];
    assert_eq!(links["active"], json!(true), "{links}");
}

/// A piece never shows a translation its original hides (thirteenth review D1, through the
/// language-aware pieces): once the original is unpublished, its published French translation
/// is left out of a content piece and of a term list on French pages, for an anonymous visitor
/// who saw it before (no cache keeps it).
#[corlith_db::test]
async fn pieces_never_show_a_translation_of_a_hidden_original(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let user = admin(ctx).await;
    bilingual(ctx).await;
    let principal = ctx
        .access
        .principal_for(Some(user.id))
        .await
        .expect("principal");
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("block"), name("basic"), "Basic piece").with_field(
                FieldDefinition::new(name("body"), "Body", name("text")).per_language(true),
            ),
        )
        .await
        .expect("subtype");
    let about = ctx
        .entity_access
        .create(
            &principal,
            name("block"),
            name("basic"),
            edit("About us", json!({ "body": "We make things." })),
        )
        .await
        .expect("block created");
    corlith_kernel::language::translation::add(
        ctx,
        &principal,
        about.id,
        "fr",
        None,
        edit("À propos", json!({ "body": "Nous fabriquons des choses." })),
    )
    .await
    .expect("block translated");
    corlith_kernel::terms::create_set(
        ctx,
        &Actor::testing_operator(),
        name("topics"),
        "Topics",
        "",
    )
    .await
    .expect("set");
    let weather = ctx
        .entity_access
        .create(
            &principal,
            name("term"),
            name("topics"),
            edit("Weather", json!({})),
        )
        .await
        .expect("term");
    corlith_kernel::language::translation::add(
        ctx,
        &principal,
        weather.id,
        "fr",
        None,
        edit("Météo", json!({})),
    )
    .await
    .expect("term translated");
    ctx.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "anonymous",
            "block.view_published",
        )
        .await
        .expect("granted");
    let mut root = login(&app, "root").await;
    let response = save(
        &mut root,
        json!([
            { "id": "about", "zone": "feature", "piece": { "kind": "content", "item": about.id } },
            { "id": "topics", "zone": "feature", "piece": { "kind": "terms", "set": "topics", "limit": 5 } },
        ]),
    )
    .await;
    assert_redirect(&response, 303, URL);

    let mut visitor = visitor(&app).await;
    let french = pieces(&mut visitor, "/fr", "Site/Home", "feature").await;
    assert_eq!(ids(&french), ["about", "topics"]);
    assert_eq!(french[0]["item"]["title"], json!("À propos"));
    assert_eq!(french[1]["terms"][0]["title"], json!("Météo"));

    // The originals are unpublished; their French translations stay published.
    for (id, title) in [(about.id, "About us"), (weather.id, "Weather")] {
        let stored = ctx.entities.get_raw(id).await.expect("original");
        ctx.entity_access
            .update(
                &principal,
                id,
                stored.revision_id,
                corlith_kernel::EntityEdit {
                    title: title.to_owned(),
                    published: false,
                    fields: stored.fields.clone().into_iter().collect(),
                },
            )
            .await
            .expect("unpublished");
    }
    for path in ["/fr", "/"] {
        let shown = pieces(&mut visitor, path, "Site/Home", "feature").await;
        assert!(ids(&shown).is_empty(), "{path}: {shown:?}");
        let text = serde_json::to_string(&shown).expect("json");
        assert!(
            !text.contains("propos") && !text.contains("Météo"),
            "{path}: {text}"
        );
    }
}

/// A language condition must name one of the site's languages.
#[corlith_db::test]
async fn a_language_condition_names_a_configured_language(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    bilingual(ctx).await;
    let mut root = login(&app, "root").await;
    let response = save(
        &mut root,
        json!([text(
            "german",
            "feature",
            "Hallo",
            json!({ "languages": ["de"] })
        )]),
    )
    .await;
    let errors = errors_after(&mut root, &response, URL).await;
    assert!(
        errors["placements.german.conditions.languages"].is_string(),
        "{errors}"
    );
    let response = save(
        &mut root,
        json!([text(
            "french",
            "feature",
            "Salut",
            json!({ "languages": ["FR"] })
        )]),
    )
    .await;
    assert_redirect(&response, 303, URL);
    let listed = page(&mut root, URL, "Admin/Placements/Index").await;
    assert_eq!(
        listed.props["languages"],
        json!([{ "name": "en", "label": "English" }, { "name": "fr", "label": "Français" }])
    );
}

#[corlith_db::test]
async fn without_a_theme_the_announcement_zone_shows_its_pieces(db: Db) {
    let app = app(db).await;
    admin(app.context()).await;
    let mut root = login(&app, "root").await;
    let response = save(
        &mut root,
        json!([text("notice", "announcement", "Closed today", json!({}))]),
    )
    .await;
    assert_redirect(&response, 303, URL);
    let mut visitor = visitor(&app).await;
    let home = page(&mut visitor, "/", "Site/Home").await;
    assert_eq!(home.props["theme"]["id"], Value::Null);
    let zones = home.props["theme"]["zones"].as_array().expect("zones");
    assert!(zones.contains(&json!("announcement")), "{zones:?}");
    assert_eq!(
        ids(&pieces(&mut visitor, "/", "Site/Home", "announcement").await),
        ["notice"]
    );
}
