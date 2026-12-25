//! Dashboard, configuration, assistant and the public site, plus the `page.props` hook.

mod common;

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_ai::testing::{MockProvider, placeholder_config, submission, text_reply};
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_http::testing::TestClient;
use corlith_kernel::HOOK_PAGE_PROPS;
use serde_json::{Value, json};

#[corlith_db::test]
async fn dashboard(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    article(ctx, "One", true, Some(&root)).await;
    article(ctx, "Two", false, None).await;
    let mut client = login(&app, "root").await;
    let page = page(&mut client, "/admin", "Admin/Dashboard").await;
    assert_props(
        &page,
        &[
            "stats",
            "recent",
            "warnings",
            "backups",
            "backup_records",
            "backup_mail",
            "can_back_up",
            "time_zone_settings",
            "first_steps",
            "cards",
            "plugin_news",
        ],
    );
    assert_eq!(page.props["warnings"], json!([]));
    assert_eq!(page.props["backups"], json!(null), "it makes none");
    // Not a site `corlith setup` made.
    assert_eq!(page.props["first_steps"], json!([]));
    assert_eq!(
        page.props["stats"],
        json!({ "content": 2, "users": 1, "plugins": 0 })
    );
    let recent = page.props["recent"].as_array().expect("recent");
    assert_eq!(recent.len(), 2);
    assert_keys(&recent[0], &SUMMARY_KEYS);
    assert_eq!(recent[0]["title"], json!("Two"));
}

/// Where backups go and why one failed is for whoever may see the site's status.
#[corlith_db::test]
async fn the_dashboard_says_how_scheduled_backups_stand(db: Db) {
    let dir = tempfile::tempdir().expect("a directory");
    let backups = dir.path().join("backups");
    let app = app_with(db, |builder| {
        builder.settings(|settings| {
            settings.backup.schedule.when = Some("0 3 * * *".to_owned());
            settings.backup.schedule.dir = Some(backups.clone());
            settings.backup.schedule.unencrypted = true;
        })
    })
    .await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "writer", &["admin.access"]).await;
    user(ctx, "wanda", &["writer"]).await;
    let mut root = login(&app, "root").await;
    let shown = page(&mut root, "/admin", "Admin/Dashboard").await;
    assert_eq!(shown.props["backups"]["health"], "waiting");
    let mut wanda = login(&app, "wanda").await;
    let shown = page(&mut wanda, "/admin", "Admin/Dashboard").await;
    assert_eq!(shown.props["backups"], json!(null));
    assert_eq!(shown.props["backup_records"], json!([]));
}

/// A backup is started by an administrator who confirmed that it is them, and by nobody else: not by
/// whoever may only see the site's status, nor by whoever may not see the administration.
#[corlith_db::test]
async fn only_an_administrator_who_confirmed_it_starts_a_backup(db: Db) {
    let dir = tempfile::tempdir().expect("a directory");
    let backups = dir.path().join("backups");
    let mut settings = corlith_core::Settings::default();
    settings.backup.schedule.when = Some("0 3 * * *".to_owned());
    std::fs::create_dir(&backups).expect("made");
    settings.backup.schedule.dir = Some(backups);
    settings.backup.schedule.unencrypted = true;
    let schedule = settings.backup.schedule.clone();
    let module = corlith_backup::schedule::ScheduledBackups::new(&settings);
    let app = app_with(db, |builder| {
        builder
            .module(module)
            .settings(|settings| settings.backup.schedule = schedule)
    })
    .await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "watcher", &["admin.access", "site.status"]).await;
    user(ctx, "wanda", &["watcher"]).await;
    role(ctx, "outsider", &["site.status"]).await;
    user(ctx, "otto", &["outsider"]).await;
    role(ctx, "writer", &["admin.access"]).await;
    user(ctx, "will", &["writer"]).await;
    let now = async |client: &mut TestClient| {
        send(
            client,
            Method::POST,
            "/admin/backups/now",
            json!({}),
            "/admin",
        )
        .await
    };
    let asked = async || {
        let query = corlith_kernel::governance::AuditQuery {
            action: Some("backup.start".to_owned()),
            ..Default::default()
        };
        let log = corlith_kernel::governance::audit_log(ctx, &query).await;
        log.expect("read").total
    };

    for name in ["wanda", "otto"] {
        let mut client = login(&app, name).await;
        let refused = now(&mut client).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{name}");
    }
    let mut root = sign_in(&app, "root").await;
    now(&mut root).await;
    assert_eq!(asked().await, 0, "it is not confirmed yet");
    step_up(&mut root).await;
    let done = now(&mut root).await;
    assert!(done.status.is_redirection(), "{}", done.text());
    assert_eq!(asked().await, 1);

    // What became of it is listed for whoever may see the site's status, and the choice about mail
    // is an administrator's own.
    corlith_jobs::testing::InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("jobs run");
    let shown = page(&mut root, "/admin", "Admin/Dashboard").await;
    assert_eq!(shown.props["backup_records"][0]["state"], "kept");
    assert_eq!(shown.props["backup_records"][0]["asked"], true);
    assert_eq!(
        shown.props["backup_mail"],
        json!({ "wanted": true, "to_all": false })
    );
    let mut wanda = login(&app, "wanda").await;
    let shown = page(&mut wanda, "/admin", "Admin/Dashboard").await;
    assert_eq!(shown.props["backup_records"][0]["state"], "kept");
    assert_eq!(shown.props["backup_mail"], json!(null));
    // Without that right nothing is sent of the runs there are.
    let mut will = login(&app, "will").await;
    let shown = page(&mut will, "/admin", "Admin/Dashboard").await;
    assert_eq!(shown.props["backups"], json!(null));
    assert_eq!(shown.props["backup_records"], json!([]));
    let turn_off = async |client: &mut TestClient| {
        send(
            client,
            Method::PUT,
            "/admin/backups/notices",
            json!({ "wanted": false }),
            "/admin",
        )
        .await
    };
    assert_eq!(turn_off(&mut wanda).await.status, StatusCode::FORBIDDEN);
    assert!(turn_off(&mut root).await.status.is_redirection());
    let shown = page(&mut root, "/admin", "Admin/Dashboard").await;
    assert_eq!(
        shown.props["backup_mail"],
        json!({ "wanted": false, "to_all": true })
    );
}

#[corlith_db::test]
async fn configuration(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;
    let page = page(&mut client, "/admin/config", "Admin/Config/Index").await;
    assert_props(
        &page,
        &[
            "site_settings",
            "images",
            "home_item",
            "home_listings",
            "time_zone",
            "export_available",
            "import_preview",
            "max_archive_bytes",
        ],
    );
    assert_eq!(
        page.props["site_settings"],
        json!({ "name": "Corlith", "front_page_subtype": "", "visitor_account_links": true, "home_page": "" })
    );
    assert_eq!(page.props["export_available"], json!(true));

    let referer = "/admin/config";
    let response = send(
        &mut client,
        Method::PUT,
        referer,
        json!({ "name": " ", "front_page_subtype": "nope" }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(
        keys(&errors).into_iter().collect::<Vec<_>>(),
        ["front_page_subtype", "name"]
    );
    let response = send(
        &mut client,
        Method::PUT,
        referer,
        json!({ "name": "Bad", "front_page_subtype": "Not Valid" }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(
        errors,
        json!({ "front_page_subtype": "is not a content subtype" })
    );

    let response = send(
        &mut client,
        Method::PUT,
        referer,
        json!({ "name": " My Site ", "front_page_subtype": "page" }),
        referer,
    )
    .await;
    assert_redirect(&response, 303, referer);
    let next = client.follow(&response, true).await.page();
    assert_eq!(
        next.props["site_settings"],
        json!({ "name": "My Site", "front_page_subtype": "page", "visitor_account_links": true, "home_page": "" })
    );
    assert_eq!(ctx.site().await.expect("site").front_page_subtype, "page");
}

#[corlith_db::test]
async fn site_pages_and_front_page_subtype(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let story = article(ctx, "Story", true, Some(&root)).await;
    let mut client = visitor(&app).await;

    let home = page(&mut client, "/", "Site/Home").await;
    assert_props(
        &home,
        &["items", "urls", "layout", "displays", "markup", "media"],
    );
    assert_keys(&home.props["items"], &PAGINATED_KEYS);
    assert_eq!(home.props["items"]["limit"], json!(10));
    let item = &home.props["items"]["items"][0];
    assert_keys(item, &ENTITY_KEYS);
    // Public pages never name an author by username (account cards: only a public card's
    // byline, and the site shows none by default).
    assert_eq!(item["owner"], Value::Null);
    assert_eq!(item["fields"], json!({ "body": "Body text" }));

    let entity = page(
        &mut client,
        &format!("/content/{}", story.id),
        "Site/Entity",
    )
    .await;
    assert_props(
        &entity,
        &[
            "subtype", "entity", "layout", "media", "display", "byline", "markup", "urls",
        ],
    );
    assert_keys(&entity.props["subtype"], &SUBTYPE_KEYS);
    assert_keys(&entity.props["entity"], &ENTITY_KEYS);
    assert_eq!(
        client
            .inertia_get(&format!("/content/{}", uuid::Uuid::now_v7()))
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    ctx.save_site(corlith_kernel::SiteConfig {
        slogan: String::new(),
        name: "S".into(),
        front_page_subtype: "page".into(),
        visitor_account_links: true,
        icon: None,
        home_page: String::new(),
    })
    .await
    .expect("saved");
    let home = page(&mut client, "/?offset=0", "Site/Home").await;
    assert_eq!(home.props["items"]["total"], json!(0));

    // Without the view permission, nothing is listed and nothing can be opened.
    ctx.roles
        .revoke(
            &corlith_auth::testing::authorized(),
            "anonymous",
            "content.view_published",
        )
        .await
        .expect("revoke");
    ctx.save_site(corlith_kernel::SiteConfig {
        slogan: String::new(),
        name: "S".into(),
        front_page_subtype: String::new(),
        visitor_account_links: true,
        icon: None,
        home_page: String::new(),
    })
    .await
    .expect("saved");
    let home = page(&mut client, "/", "Site/Home").await;
    assert_eq!(home.props["items"]["items"], json!([]));
    assert_eq!(
        client
            .inertia_get(&format!("/content/{}", story.id))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[corlith_db::test]
async fn page_props_hook_extends_shared_props_and_failures_do_not_break_pages(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    ctx.hooks.register(
        HOOK_PAGE_PROPS,
        "test",
        0,
        handler_fn(|mut props: Value| async move {
            props["banner"] = json!("Maintenance tonight");
            props["auth"] = json!({ "is_admin": true });
            Ok(props)
        }),
    );
    ctx.hooks.register(
        HOOK_PAGE_PROPS,
        "broken",
        1,
        handler_fn(|_| async { Err(corlith_core::Error::plugin("boom")) }),
    );
    ctx.hooks.register(
        HOOK_PAGE_PROPS,
        "weird",
        2,
        handler_fn(|_| async { Ok(json!("not an object")) }),
    );
    let mut client = visitor(&app).await;
    let page = page(&mut client, "/login", "Auth/Login").await;
    assert_eq!(
        page.props["auth"]["is_admin"],
        json!(false),
        "core props cannot be replaced"
    );
    // The last handler returned garbage, so only the core props survive...
    assert!(page.props.get("banner").is_none());

    ctx.hooks.remove_provider("weird");
    let page = common::page(&mut client, "/login", "Auth/Login").await;
    assert_eq!(page.props["banner"], json!("Maintenance tonight"));
    assert_eq!(page.props["auth"]["is_admin"], json!(false));
}

#[corlith_db::test]
async fn assistant_unconfigured(db: Db) {
    let app = app(db).await;
    admin(app.context()).await;
    let mut client = login(&app, "root").await;
    let page = page(&mut client, "/admin/assistant", "Admin/Assistant").await;
    assert_props(&page, &["configured", "draft"]);
    assert_eq!(page.props["configured"], json!(false));
    assert_eq!(page.props["draft"], Value::Null);
    let referer = "/admin/assistant";
    let response = send(
        &mut client,
        Method::POST,
        referer,
        json!({ "instructions": "Make a plugin", "plugin_id": "" }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert!(
        errors["instructions"]
            .as_str()
            .expect("message")
            .contains("not configured")
    );
}

#[corlith_db::test]
async fn assistant_drafts_with_the_injected_provider(db: Db) {
    let files = plugin_files("greeter");
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, c)| (p.as_str(), c.as_str()))
        .collect();
    let provider = Arc::new(
        MockProvider::new()
            .then(Ok(text_reply("thinking out loud")))
            .then(Ok(submission(
                &files,
                &[],
                &[("log", "Write greetings to the log")],
                "A greeter",
            ))),
    );
    let app = app_with(db, |builder| {
        builder
            .model_provider(provider.clone())
            .assistant_config(placeholder_config())
    })
    .await;
    admin(app.context()).await;
    let mut client = login(&app, "root").await;
    let page = page(&mut client, "/admin/assistant", "Admin/Assistant").await;
    assert_eq!(page.props["configured"], json!(true));

    let referer = "/admin/assistant";
    let response = send(
        &mut client,
        Method::POST,
        referer,
        json!({ "instructions": "  ", "plugin_id": "" }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert!(errors["instructions"].is_string());
    let response = send(
        &mut client,
        Method::POST,
        referer,
        json!({ "instructions": "x", "plugin_id": "Bad Id" }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(errors, json!({ "plugin_id": "must be a key" }));

    let response = send(
        &mut client,
        Method::POST,
        referer,
        json!({ "instructions": "Greet visitors", "plugin_id": "greeter" }),
        referer,
    )
    .await;
    assert_eq!(response.status, StatusCode::OK);
    let page = corlith_http::testing::assert_inertia_component(&response, "Admin/Assistant");
    let draft = &page.props["draft"];
    assert_keys(
        draft,
        &[
            "summary",
            "requested_capabilities",
            "dependencies",
            "capability_changes",
            "warnings",
            "files",
        ],
    );
    assert_eq!(draft["summary"], json!("A greeter"));
    assert_eq!(
        draft["requested_capabilities"],
        json!([{ "capability": "log", "reason": "Write greetings to the log" }])
    );
    assert_eq!(draft["warnings"], json!([]));
    assert_keys(&draft["files"][0], &["path", "content"]);
    assert_eq!(draft["files"].as_array().expect("files").len(), 2);
    assert_eq!(provider.remaining(), 0);
}

/// The `visitor_account_links` setting: on unless turned off; off, the server tells public
/// pages to draw no account link for a visitor, also for pages already cached. It hides
/// links only.
#[corlith_db::test]
async fn visitor_account_links_can_be_turned_off(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = visitor(&app).await;
    let mut root = login(&app, "root").await;
    let shown = json!({ "name": "Corlith" });
    let hidden = json!({ "name": "Corlith", "account_links": false });

    // By default nothing is said, and the page is cached.
    assert_eq!(
        page(&mut client, "/", "Site/Home").await.props["site"],
        shown
    );
    let hits = ctx.pages.stats().hits;
    assert_eq!(
        page(&mut client, "/", "Site/Home").await.props["site"],
        shown
    );
    assert!(ctx.pages.stats().hits > hits, "the front page is cached");

    for links in [false, true] {
        let response = send(
            &mut root,
            Method::PUT,
            "/admin/config",
            json!({ "name": "Corlith", "front_page_subtype": "", "visitor_account_links": links }),
            "/admin/config",
        )
        .await;
        assert_redirect(&response, 303, "/admin/config");
        let expected = if links { &shown } else { &hidden };
        // The first request after the change, then one answered from the cache.
        let hits = ctx.pages.stats().hits;
        for _ in 0..2 {
            let home = client.inertia_get("/").await.page();
            assert_eq!(&home.props["site"], expected);
            assert_eq!(home.props["auth"]["user"], Value::Null);
        }
        assert!(ctx.pages.stats().hits > hits, "the front page is cached");
        if !links {
            let html = client.get("/").await.text();
            assert!(!html.contains("/login"), "{html}");
            // Signed-in people keep what their own links are drawn from.
            let home = root.inertia_get("/").await.page();
            assert_eq!(home.props["auth"]["user"]["username"], "root");
            // Only links are hidden: the sign-in page answers as before.
            let sign_in = client.inertia_get("/login").await;
            assert_eq!(sign_in.page().component, "Auth/Login");
        }
    }
}

/// Configuration made before the setting existed still imports, and shows the links.
#[test]
fn site_documents_without_visitor_account_links_are_accepted() {
    use corlith_entity::ConfigSchema as _;
    let problems = |data: Value| corlith_kernel::SiteSchema.validate("system.site", &data, None);
    let old = json!({ "name": "Site", "front_page_subtype": "" });
    assert!(problems(old.clone()).is_empty());
    let read: corlith_kernel::SiteConfig = serde_json::from_value(old).expect("reads");
    assert!(read.visitor_account_links);
    assert!(problems(json!({ "name": "Site", "visitor_account_links": false })).is_empty());
    assert!(!problems(json!({ "name": "Site", "visitor_account_links": "no" })).is_empty());
}

/// The site's icon: a public picture of the media library, linked on every page (public, sign-in
/// and admin) while its file is there and public; anything else is refused and never linked.
#[corlith_db::test]
async fn the_sites_icon_is_a_public_picture_linked_on_every_page(db: Db) {
    use corlith_kernel::media::NewUpload;
    use corlith_media::Visibility;
    // A 1x1 GIF.
    const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let root = ctx
        .access
        .principal_for(Some(root.id))
        .await
        .expect("principal");
    let mut files = Vec::new();
    for visibility in [Visibility::Public, Visibility::Private] {
        files.push(
            ctx.media
                .upload(
                    ctx,
                    &root,
                    &corlith_kernel::governance::Actor::principal(&root),
                    None,
                    NewUpload {
                        filename: "icon.gif".to_owned(),
                        declared_type: Some("image/gif".to_owned()),
                        visibility,
                    },
                    GIF,
                )
                .await
                .expect("uploaded"),
        );
    }
    let mut client = login(&app, "root").await;
    let settings = |icon: Value| json!({ "name": "Site", "front_page_subtype": "", "visitor_account_links": true, "icon": icon });
    let referer = "/admin/config";
    for refused in [json!(files[1].id), json!(uuid::Uuid::now_v7())] {
        let response = send(
            &mut client,
            Method::PUT,
            "/admin/config",
            settings(refused),
            referer,
        )
        .await;
        let errors = errors_after(&mut client, &response, referer).await;
        assert!(errors["icon"].is_string(), "{errors}");
    }
    let saved = send(
        &mut client,
        Method::PUT,
        "/admin/config",
        settings(json!(files[0].id)),
        referer,
    )
    .await;
    assert!(saved.status.is_redirection(), "{}", saved.text());
    let link = format!("<link rel=\"icon\" href=\"/files/{}\">", files[0].id);
    let mut anonymous = visitor(&app).await;
    for path in ["/", "/login"] {
        let page = anonymous.get(path).await.text();
        assert!(page.contains(&link), "{path}: {page}");
    }
    assert!(client.get("/admin").await.text().contains(&link));
    // Taken away: no page links an icon.
    send(
        &mut client,
        Method::PUT,
        "/admin/config",
        settings(Value::Null),
        referer,
    )
    .await;
    assert!(!anonymous.get("/").await.text().contains("rel=\"icon\""));
}
