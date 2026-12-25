//! What a small public site needs: a home page that is an item or a listing (one address,
//! access as the thing shown), listing pages in the sitemap, the breadcrumbs of a post, and the
//! author of a feed's entries — on every backend.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_kernel::cards::{self, CardSettings, Pages};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::language::{self, Direction, Language};
use corlith_kernel::listings;
use corlith_kernel::{AppContext, EntityEdit, SiteConfig};
use corlith_listing::Listing;
use serde_json::{Value, json};

fn config(home_page: impl Into<String>) -> SiteConfig {
    SiteConfig {
        name: "S".into(),
        front_page_subtype: String::new(),
        visitor_account_links: true,
        home_page: home_page.into(),
        slogan: String::new(),
        icon: None,
    }
}

async fn home_is(ctx: &AppContext, value: impl Into<String>) {
    ctx.save_site(config(value)).await.expect("saved");
}

async fn blog(ctx: &AppContext) {
    let listing: Listing = serde_json::from_value(json!({
        "name": "blog",
        "label": "Blog",
        "entity_type": "content",
        "subtypes": ["article"],
        "page_size": 1,
        "paging": "pages",
        "sort": [{ "by": "title" }],
        "page": { "path": "/blog", "title": "Our blog", "feed": "atom", "breadcrumbs": true },
    }))
    .expect("a listing");
    listings::save(ctx, &Actor::testing_operator(), listing, true)
        .await
        .expect("saved");
}

fn crumbs(layout: &Value) -> Vec<(String, Value)> {
    layout["breadcrumbs"]
        .as_array()
        .expect("breadcrumbs")
        .iter()
        .map(|crumb| {
            let title = crumb["title"].as_str().expect("title").to_owned();
            (title, crumb["href"].clone())
        })
        .collect()
}

/// The site shows bylines, and `account` has a public card named "Ada Lovelace".
async fn byline(ctx: &AppContext, account: &corlith_auth::User) {
    cards::save_settings(
        ctx,
        &Actor::testing_operator(),
        CardSettings {
            pages: Pages::Authors,
            bylines: true,
            fields: Default::default(),
        },
    )
    .await
    .expect("card settings");
    governance::grant(
        ctx,
        &Actor::testing_operator(),
        corlith_auth::AUTHENTICATED_ROLE,
        cards::CARDS_PUBLISH_OWN,
        false,
    )
    .await
    .expect("grants");
    let principal = ctx
        .access
        .principal_for(Some(account.id))
        .await
        .expect("principal");
    let agreed = cards::Consent::offered(
        &cards::settings(ctx).await.expect("settings"),
        &cards::subtype(ctx).await.expect("subtype"),
    );
    cards::save(
        ctx,
        &principal,
        &Actor::unattended(account.id),
        account.id,
        None,
        EntityEdit {
            title: "Ada Lovelace".to_owned(),
            published: true,
            fields: Default::default(),
        },
        Some(agreed),
    )
    .await
    .expect("card saved");
}

/// Whether item pages say type, author and date is each content type's own setting.
#[corlith_db::test]
async fn a_content_type_decides_whether_its_pages_say_type_and_date(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let story = article(ctx, "Story", true, Some(&root)).await;
    let mut anonymous = visitor(&app).await;
    let path = format!("/content/{}", story.id);
    let shown = page(&mut anonymous, &path, "Site/Entity").await;
    assert_eq!(shown.props["byline"], json!(true));

    let mut signed_in = login(&app, "root").await;
    let address = "/admin/structure/content/article/presentations/full";
    let form = page(&mut signed_in, address, "Admin/Display/Presentation").await;
    let mut body = form.props["document"].clone();
    body["byline"] = json!(false);
    body.as_object_mut().expect("document").remove("name");
    let response = send(&mut signed_in, Method::PUT, address, body, address).await;
    assert_redirect(&response, 303, address);
    let shown = page(&mut anonymous, &path, "Site/Entity").await;
    assert_eq!(shown.props["byline"], json!(false));
}

#[corlith_db::test]
async fn an_item_as_the_home_page_has_one_address_and_its_own_access(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let about = article(ctx, "About us", true, Some(&root)).await;
    let draft = article(ctx, "Secret draft", false, Some(&root)).await;
    let mut editor = login(&app, "root").await;
    let form = format!("/admin/content/content/{}", about.id);
    // The first alias is a former address of it afterwards.
    for alias in ["/about-us", "/about"] {
        let stored = ctx.entities.get_raw(about.id).await.expect("stored");
        let body = json!({
            "title": "About us", "published": true, "fields": about.fields,
            "revision_id": stored.revision_id, "path": { "alias": alias, "manual": true },
        });
        let response = send(
            &mut editor,
            Method::PUT,
            &form,
            body,
            &format!("{form}/edit"),
        )
        .await;
        assert!(response.status.is_redirection(), "{}", response.text());
    }
    let mut languages = ctx.languages.settings().await.expect("languages");
    languages.languages.push(Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    language::save_settings(ctx, &Actor::testing_operator(), languages)
        .await
        .expect("languages");
    let principal = ctx.access.principal_for(Some(root.id)).await.expect("root");
    let french = language::translation::add(
        ctx,
        &principal,
        about.id,
        "fr",
        None,
        EntityEdit {
            title: "À propos".into(),
            published: true,
            fields: serde_json::Map::new(),
        },
    )
    .await
    .expect("translated");
    let mut anonymous = visitor(&app).await;

    // Only a published item or a listing with a page can be chosen.
    for bad in [
        format!("item:{}", draft.id),
        format!("item:{}", uuid::Uuid::now_v7()),
        "listing:nope".to_owned(),
        "about".to_owned(),
    ] {
        let error = ctx.save_site(config(bad.clone())).await.expect_err(&bad);
        assert!(error.to_string().contains("home_page"), "{bad}: {error}");
    }

    // Before the choice the list, and the item at its alias (cached for the visitor).
    let before = page(&mut anonymous, "/", "Site/Home").await;
    assert!(before.props["items"].is_object());
    page(&mut anonymous, "/about", "Site/Entity").await;
    let translated = format!("/content/{}", french.id);
    for (path, to) in [("/about-us", "/about"), (&translated, "/fr/about")] {
        let response = anonymous.get(path).await;
        assert_eq!(response.status, StatusCode::MOVED_PERMANENTLY, "{path}");
        assert_eq!(response.location(), Some(to), "{path}");
    }

    home_is(ctx, format!("item:{}", about.id)).await;
    let home = page(&mut anonymous, "/", "Site/Home").await;
    assert_eq!(home.props["entity"]["title"], json!("About us"));
    assert_eq!(home.props["byline"], json!(false));
    assert!(home.props.get("items").is_none());
    let canonical = home.props["layout"]["canonical_url"]
        .as_str()
        .expect("canonical");
    assert!(canonical.ends_with('/'), "{canonical}");
    assert_eq!(crumbs(&home.props["layout"]).len(), 1);
    assert_eq!(home.props["layout"]["meta"]["og"]["type"], json!("website"));

    // Its other addresses go to `/`, temporarily: its former ones and those of its translations
    // too (sixty-ninth review BJ6).
    for (path, to) in [
        ("/about".to_owned(), "/"),
        (format!("/content/{}", about.id), "/"),
        ("/about-us".to_owned(), "/"),
        (translated, "/fr"),
    ] {
        let response = anonymous.get(&path).await;
        assert_eq!(response.status, StatusCode::FOUND, "{path}");
        assert_eq!(response.location(), Some(to), "{path}");
    }
    // The sitemap lists it once, as the front page.
    let sitemap = anonymous.get("/sitemap/1.xml").await.text();
    assert!(!sitemap.contains("/about<"), "{sitemap}");
    assert!(!sitemap.contains(&about.id.to_string()), "{sitemap}");

    // A visitor who may not view it gets the list, and learns nothing of it.
    governance::save_grants(
        ctx,
        &Actor::testing_operator(),
        [("anonymous".to_owned(), Vec::new())].into(),
        false,
        &[],
    )
    .await
    .expect("revoked");
    let home = page(&mut anonymous, "/", "Site/Home").await;
    assert!(home.props.get("entity").is_none());
    assert_eq!(home.props["items"]["items"], json!([]));
    assert_eq!(anonymous.get("/about").await.status, StatusCode::NOT_FOUND);
    // Its author still has it at `/`.
    let mut signed_in = login(&app, "root").await;
    let home = page(&mut signed_in, "/", "Site/Home").await;
    assert_eq!(home.props["entity"]["title"], json!("About us"));
}

#[corlith_db::test]
async fn a_listing_as_the_home_page_and_in_the_sitemap_breadcrumbs_and_feed(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    blog(ctx).await;
    let first = article(ctx, "First post", true, Some(&root)).await;
    article(ctx, "Second post", true, Some(&root)).await;
    let mut anonymous = visitor(&app).await;

    // As an ordinary page: in the sitemap, and in the breadcrumbs of what it lists.
    let sitemap = anonymous.get("/sitemap/1.xml").await.text();
    assert!(sitemap.contains("/blog<"), "{sitemap}");
    let post = page(
        &mut anonymous,
        &format!("/content/{}", first.id),
        "Site/Entity",
    )
    .await;
    let trail = crumbs(&post.props["layout"]);
    assert_eq!(
        trail[1],
        ("Our blog".to_owned(), json!("/blog")),
        "{trail:?}"
    );
    assert_eq!(trail.len(), 3);
    // No bylines, no author.
    let feed = anonymous.get("/blog/feed").await.text();
    assert!(!feed.contains("<author>"), "{feed}");

    byline(ctx, &root).await;
    let feed = anonymous.get("/blog/feed").await.text();
    assert!(
        feed.contains("<author><name>Ada Lovelace</name></author>"),
        "{feed}"
    );
    assert!(!feed.contains("root"), "{feed}");

    home_is(ctx, "listing:blog").await;
    let home = page(&mut anonymous, "/", "Site/Home").await;
    assert_eq!(home.props["listing"]["path"], json!("/"));
    assert_eq!(
        home.props["results"]["items"][0]["title"],
        json!("First post")
    );
    let second = page(&mut anonymous, "/?page=2", "Site/Home").await;
    assert_eq!(
        second.props["results"]["items"][0]["title"],
        json!("Second post")
    );
    let response = anonymous.get("/blog?page=2").await;
    assert_eq!(response.status, StatusCode::FOUND);
    assert_eq!(response.location(), Some("/?page=2"));
    assert_eq!(anonymous.get("/blog/feed").await.status, StatusCode::OK);
    let sitemap = anonymous.get("/sitemap/1.xml").await.text();
    assert!(!sitemap.contains("/blog<"), "{sitemap}");
    let post = page(
        &mut anonymous,
        &format!("/content/{}", first.id),
        "Site/Entity",
    )
    .await;
    // Its crumb would be the home crumb: said once.
    let trail = crumbs(&post.props["layout"]);
    assert_eq!(trail.len(), 2, "{trail:?}");
    assert_eq!(trail[0].1, json!("/"));

    // One that asks to be left out of search engines is in no sitemap as the home page either.
    let mut hidden = listings::get(ctx, "blog").await.expect("there");
    hidden.page.as_mut().expect("a page").noindex = true;
    let operator = Actor::testing_operator();
    listings::save(ctx, &operator, hidden, false)
        .await
        .expect("saved");
    let sitemap = anonymous.get("/sitemap/1.xml").await.text();
    assert!(
        !sitemap.contains("/</loc>") && sitemap.contains("<loc>"),
        "{sitemap}"
    );

    home_is(ctx, "").await;
    let home = page(&mut anonymous, "/", "Site/Home").await;
    assert!(home.props["items"].is_object());
}
