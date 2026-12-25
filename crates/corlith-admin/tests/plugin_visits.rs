//! Page views as plugins are told of them (`page.viewed`, interface 0.3), on the site's real
//! pages with a real guest that keeps what it is told.

mod common;
#[path = "../../corlith-kernel/tests/common_clerk/mod.rs"]
mod common_clerk;

use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::StatusCode;
use common_clerk::{done, hire, install_and_enable, package};
use corlith_cache::ManualClock;
use corlith_core::Identifier;
use corlith_db::Db;
use corlith_db::sea_query::Query;
use corlith_entity::{EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_http::testing::{TestClient, get};
use corlith_kernel::AppContext;
use corlith_kernel::plugin_events;
use corlith_kernel::plugin_mail_jobs::each_minute;
use corlith_kernel::plugin_visits::deliver;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const BROWSER: &str = "Mozilla/5.0 (X11; Linux x86_64) Firefox/140.0";

async fn look(
    client: &mut TestClient,
    path: &str,
    address: &str,
    headers: &[(&str, &str)],
) -> StatusCode {
    let mut request = get(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let mut request = request.body(Body::empty()).expect("request");
    let peer: SocketAddr = format!("{address}:4711").parse().expect("an address");
    request.extensions_mut().insert(ConnectInfo(peer));
    client.send(request).await.status
}

/// Every visit the plugin was told of, once there are `count` (it is told in the background).
async fn told(ctx: &AppContext, count: usize) -> Vec<Value> {
    deliver(ctx).await;
    let query = json!({"do": "query", "in": "seen", "query": {}});
    let mut page = done(ctx, "clerk", query.clone()).await;
    for _ in 0..600 {
        if page["items"].as_array().expect("items").len() >= count {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        page = done(ctx, "clerk", query.clone()).await;
    }
    page["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["value"].clone())
        .collect()
}

#[corlith_db::test]
async fn visitors_are_counted_without_being_named(db: Db) {
    let app = common::app_with(db, |builder| {
        builder.settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.plugins.call_timeout_ms = 60_000;
        })
    })
    .await;
    let ctx = app.context();
    common::admin(ctx).await;
    let mut client = common::visitor(&app).await;
    // Nobody listens yet: nothing waits.
    look(&mut client, "/", "192.0.2.1", &[("user-agent", BROWSER)]).await;
    assert!(format!("{:?}", ctx.visits_for_tests()).contains("waiting: 0"));
    hire(ctx, "clerk").await;

    let headers = [
        ("user-agent", BROWSER),
        ("referer", "https://news.example/a?b=c"),
        ("accept-language", "fr-CH, en;q=0.5"),
        // From nobody the site trusts.
        ("cf-ipcountry", "CH"),
    ];
    let path = "/?utm_source=letter&token=hidden";
    assert_eq!(
        look(&mut client, path, "192.0.2.1", &headers).await,
        StatusCode::OK
    );
    look(&mut client, "/", "192.0.2.1", &[("user-agent", BROWSER)]).await;
    look(&mut client, "/", "192.0.2.2", &[("user-agent", BROWSER)]).await;
    // Programs, pages only prepared, what is no page, and the site's own places.
    look(
        &mut client,
        "/",
        "192.0.2.3",
        &[("user-agent", "Googlebot/2.1")],
    )
    .await;
    look(&mut client, "/", "192.0.2.3", &[]).await;
    let prepared = [("user-agent", BROWSER), ("sec-purpose", "prefetch")];
    look(&mut client, "/", "192.0.2.3", &prepared).await;
    // Part of a page that is open already: a region that asks for itself again, or takes an answer.
    let version = client.version().unwrap_or_default().to_owned();
    for why in ["refresh", "answer"] {
        let part = [
            ("user-agent", BROWSER),
            ("x-inertia", "true"),
            ("x-inertia-version", version.as_str()),
            ("x-corlith-region", why),
        ];
        assert_eq!(
            look(&mut client, "/", "192.0.2.3", &part).await,
            StatusCode::OK
        );
    }
    for path in ["/nowhere", "/login", "/robots.txt"] {
        look(&mut client, path, "192.0.2.3", &[("user-agent", BROWSER)]).await;
    }
    // Those who run the site.
    let mut editor = common::login(&app, "root").await;
    for path in ["/", "/admin"] {
        look(&mut editor, path, "192.0.2.4", &[("user-agent", BROWSER)]).await;
    }

    // Those who ask not to be: the page is the same.
    for signal in ["sec-gpc", "dnt"] {
        let asks = [("user-agent", BROWSER), (signal, "1")];
        let status = look(&mut client, "/", "192.0.2.5", &asks).await;
        assert_eq!(status, StatusCode::OK);
    }

    let waiting = format!("{:?}", ctx.visits_for_tests());
    assert!(waiting.contains("waiting: 3"), "{waiting}");
    let visits = told(ctx, 3).await;
    assert_eq!(visits.len(), 3, "{visits:?}");
    let first = visits
        .iter()
        .find(|visit| visit["referrer"] == "news.example")
        .expect("the first");
    assert_eq!(first["path"], "/");
    assert_eq!(first["campaign"]["source"], "letter");
    assert_eq!(first["language"], "fr");
    assert_eq!(first["device"], "desktop");
    assert_eq!(first["country"], Value::Null);
    let mut visitors: Vec<_> = visits
        .iter()
        .map(|visit| visit["visitor"].as_str().expect("a digest"))
        .collect();
    visitors.sort_unstable();
    visitors.dedup();
    assert_eq!(visitors.len(), 2, "two addresses, two visitors");
    let all = json!(visits).to_string();
    for secret in ["192.0.2", "Firefox", "Mozilla", "hidden", "b=c"] {
        assert!(!all.contains(secret), "{secret}: {all}");
    }
}

/// A visit names the item its page showed, at whatever address; but none that only the visitor
/// may open.
#[corlith_db::test]
async fn a_visit_names_the_item_only_when_anybody_may_open_it(db: Db) {
    let app = common::app_with(db, |builder| {
        builder.settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.plugins.call_timeout_ms = 60_000;
        })
    })
    .await;
    let ctx = app.context();
    common::admin(ctx).await;
    hire(ctx, "clerk").await;
    common::role(ctx, "reader", &["content.view_unpublished"]).await;
    common::user(ctx, "rita", &["reader"]).await;
    let open = common::article(ctx, "Open", true, None).await;
    let draft = common::article(ctx, "Draft", false, None).await;
    let mut guest = common::visitor(&app).await;
    let mut rita = common::login(&app, "rita").await;
    let browser = [("user-agent", BROWSER)];
    let (open_at, draft_at) = (
        format!("/content/{}", open.id),
        format!("/content/{}", draft.id),
    );
    // The second look is answered from the cache.
    for path in [open_at.as_str(), &open_at, "/"] {
        assert_eq!(
            look(&mut guest, path, "192.0.2.1", &browser).await,
            StatusCode::OK
        );
    }
    for path in [&open_at, &draft_at] {
        assert_eq!(
            look(&mut rita, path, "192.0.2.2", &browser).await,
            StatusCode::OK
        );
    }
    assert_eq!(
        look(&mut guest, &draft_at, "192.0.2.1", &browser).await,
        StatusCode::NOT_FOUND
    );
    let visits = told(ctx, 5).await;
    assert_eq!(visits.len(), 5, "{visits:?}");
    let named = json!({ "type": "content", "id": open.id, "subtype": "article" });
    for visit in &visits {
        let item = visit.get("item");
        if visit["path"] == open_at.as_str() {
            assert_eq!(item, Some(&named));
        } else {
            assert_eq!(item, None, "{visit}");
        }
    }
    assert_eq!(
        visits
            .iter()
            .filter(|visit| visit.get("item").is_some())
            .count(),
        3
    );
}

async fn salts(db: &Db) -> Vec<(String, String)> {
    db.fetch_all(
        &Query::select()
            .columns(["day", "salt"])
            .from("plugin_visit_salts")
            .to_owned(),
    )
    .await
    .expect("reads")
}

/// The digest as the kernel makes it, for one who has the salt, the address and the browser.
fn recomputed(salt: &str) -> String {
    let mut digest = Sha256::new();
    for part in [salt.as_bytes(), b"192.0.2.1", &[0], BROWSER.as_bytes()] {
        digest.update(part);
    }
    hex::encode(&digest.finalize()[..16])
}

#[corlith_db::test]
async fn a_visitor_is_one_on_every_server_for_a_day_and_nobody_after_it(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let clock = ManualClock::fixed();
    let server = async || {
        common::app_with(db.clone(), |builder| {
            builder
                .plugins_dir(dir.path())
                .clock(clock.clone())
                .settings(|settings| {
                    settings.plugins.allow_unsigned = true;
                    settings.plugins.call_timeout_ms = 60_000;
                })
        })
        .await
    };
    let one = server().await;
    common::admin(one.context()).await;
    hire(one.context(), "clerk").await;
    let two = server().await;
    let agent = [("user-agent", BROWSER)];
    let mut seen = Vec::new();
    for app in [&one, &two] {
        let mut client = common::visitor(app).await;
        look(&mut client, "/", "192.0.2.1", &agent).await;
        deliver(app.context()).await;
    }
    // The second server stops, and one starts in its place.
    drop(two);
    let two = server().await;
    look(&mut common::visitor(&two).await, "/", "192.0.2.1", &agent).await;
    for visit in told(two.context(), 1).await {
        seen.push(visit["visitor"].as_str().expect("a digest").to_owned());
    }
    let first = seen[0].clone();
    assert!(seen.iter().all(|visitor| *visitor == first), "{seen:?}");
    let stored = salts(&db).await;
    assert_eq!(stored.len(), 1);
    // While the day lasts, whoever has the salt can test a guess: that is what must end.
    assert_eq!(recomputed(&stored[0].1), first);

    clock.advance(std::time::Duration::from_secs(24 * 3600));
    each_minute(one.context()).await.expect("runs");
    assert_eq!(salts(&db).await, [], "gone without anyone visiting");
    look(&mut common::visitor(&one).await, "/", "192.0.2.1", &agent).await;
    let today = salts(&db).await;
    assert_eq!(today.len(), 1);
    assert_ne!(today[0].0, stored[0].0);
    assert_ne!(
        recomputed(&today[0].1),
        first,
        "nothing left makes yesterday's"
    );
}

/// Every event of `hook` the plugin was told of, once there are `count`.
async fn events(ctx: &AppContext, hook: &str, count: usize) -> Vec<Value> {
    plugin_events::deliver(ctx).await;
    let query = json!({"do": "query", "in": "told", "query": {"limit": 100}});
    let mut found = Vec::new();
    for _ in 0..600 {
        let page = done(ctx, "clerk", query.clone()).await;
        found = page["items"]
            .as_array()
            .expect("items")
            .iter()
            .filter(|item| item["value"]["hook"] == hook)
            .map(|item| item["value"]["event"].clone())
            .collect();
        if found.len() >= count {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    found.sort_by_key(Value::to_string);
    found
}

/// Missing addresses, searches and followed links are told without who it was, and a link only
/// to the package whose it is.
#[corlith_db::test]
async fn what_visitors_miss_search_and_follow_is_told_without_them(db: Db) {
    let app = common::app_with(db, |builder| {
        builder.settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.plugins.call_timeout_ms = 60_000;
        })
    })
    .await;
    let ctx = app.context();
    common::admin(ctx).await;
    let browser = [
        ("user-agent", BROWSER),
        ("referer", "https://news.example/a?b=c"),
    ];
    let mut client = common::visitor(&app).await;
    look(&mut client, "/nowhere", "192.0.2.1", &browser).await;
    assert!(format!("{:?}", ctx.happenings_for_tests()).contains("waiting: 0"));
    hire(ctx, "clerk").await;
    hire(ctx, "rival").await;
    common::article(ctx, "Red shoes", true, None).await;
    // Closed items: that their addresses are taken is for nobody.
    let draft = common::article(ctx, "New bags", false, None).await;
    let mut tx = ctx.db.begin_write().await.expect("begins");
    corlith_paths::store::assign_alias(
        &mut tx,
        &corlith_paths::store::AliasRequest {
            entity_type: "content".into(),
            entity_id: draft.id,
            language: corlith_paths::NO_LANGUAGE.to_owned(),
            path: "/new-bags".into(),
            manual: true,
            sources: Vec::new(),
            leave_redirect: false,
            displace: false,
            keep_redirects: 1,
        },
    )
    .await
    .expect("an address");
    tx.commit().await.expect("commits");
    let operator = corlith_kernel::governance::Actor::testing_operator();
    let id = |text: &str| Identifier::new(text).expect("a name");
    corlith_kernel::terms::create_set(ctx, &operator, id("topics"), "Topics", "")
        .await
        .expect("a set");
    let topic = FieldDefinition::new(id("topic"), "Topic", id("entity_reference"))
        .settings(json!({ "target_type": "term", "target_subtypes": ["topics"] }));
    let story = Subtype::new(id("content"), id("story"), "Story").with_field(topic);
    ctx.entity_access
        .create_subtype(&operator, story)
        .await
        .expect("a subtype");
    let data = EntityData::new("Secret topic").published(false);
    let new = NewEntity::new(id("term"), id("topics"), data);
    let term = ctx.entities.create(new, RevisionMeta::default()).await;
    let term = term.expect("a term");
    let listing = json!({ "name": "stories", "label": "Stories", "entity_type": "content",
        "subtypes": ["story"], "page": { "path": "/stories", "title": "Stories" },
        "parameter": { "kind": "term", "field": "topic", "required": true } });
    let listing = serde_json::from_value(listing).expect("a listing");
    corlith_kernel::listings::save(ctx, &operator, listing, true)
        .await
        .expect("saved");
    let (own, upper, of_a_listing) = (
        format!("/content/{}", draft.id),
        format!("/Content/{}", draft.id),
        format!("/stories/{}", term.id),
    );
    for policy in [
        corlith_paths::CasePolicy::default(),
        corlith_paths::CasePolicy::NotFound,
    ] {
        let mut settings = ctx.paths.settings().await.expect("settings");
        settings.case = policy;
        corlith_kernel::paths::save_settings(ctx, &operator, settings)
            .await
            .expect("saved");
        for path in ["/new-bags", "/New-Bags", &own, &upper, &of_a_listing] {
            let status = look(&mut client, path, "192.0.2.1", &browser).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        }
    }

    for path in [
        "/nowhere?email=ann@example.com",
        "/nowhere",
        // What may name or open something, the site's own places, and what is there.
        "/letter/ann@example.com",
        "/confirm/hT5kq0ZyV3bXw9LmN2sR8cJd",
        "/admin/nowhere",
        "/files/nowhere",
        "/",
        "/search?q=shoes+ann%40example.com+0612+345+678&page=1",
        "/search?q=ann%40example.com",
        "/search",
    ] {
        look(&mut client, path, "192.0.2.1", &browser).await;
    }
    let long = format!("/{}", "a-".repeat(300));
    look(&mut client, &long, "192.0.2.1", &browser).await;
    // A program finds a dead link, but searches for nobody.
    let program = [("user-agent", "Googlebot/2.1")];
    look(&mut client, "/dead", "192.0.2.3", &program).await;
    look(&mut client, "/search?q=robots", "192.0.2.3", &program).await;
    let mut editor = common::login(&app, "root").await;
    for path in ["/mistyped", "/search?q=secret+plan"] {
        look(&mut editor, path, "192.0.2.4", &browser).await;
    }

    // Nothing of those who ask for that.
    for signal in ["sec-gpc", "dnt"] {
        let asks = [("user-agent", BROWSER), (signal, "1")];
        for path in ["/unfollowed", "/search?q=unfollowed"] {
            look(&mut client, path, "192.0.2.5", &asks).await;
        }
    }

    let missing = events(ctx, "page.missing", 3).await;
    assert_eq!(missing.len(), 3, "{missing:?}");
    let named = |path: &str| missing.iter().find(|one| one["path"] == path);
    let nowhere = named("/nowhere").expect("told");
    assert_eq!(
        (&nowhere["count"], &nowhere["referrer"]),
        (&json!(2), &json!("news.example"))
    );
    assert!(nowhere["at"].as_str().expect("at").ends_with(":00Z"));
    assert_eq!(named("/dead").expect("told")["count"], 1);
    assert!(named(&long[..plugin_events::LONGEST]).is_some());

    let searches = events(ctx, "search.performed", 1).await;
    assert_eq!(searches.len(), 1, "{searches:?}");
    assert_eq!(searches[0]["words"], "shoes");
    assert_eq!(
        (&searches[0]["page"], &searches[0]["language"]),
        (&json!(1), &json!("en"))
    );
    assert!(searches[0]["results"].is_u64());

    // As what answers short links tells it.
    let nobody = ctx.access.principal_for(None).await.expect("nobody");

    for signal in ["sec-gpc", "dnt"] {
        let (parts, ()) = axum::http::Request::get("/go")
            .header("user-agent", BROWSER)
            .header(signal, "1")
            .body(())
            .expect("request")
            .into_parts();
        plugin_events::link_followed(ctx, &common_clerk::id("clerk"), &nobody, &parts, "/go");
    }
    let follow = |package: &str, agent: &str| {
        let (parts, ()) = axum::http::Request::get("/go?utm_campaign=may&token=hidden")
            .header("user-agent", agent)
            .header("referer", "https://news.example/a?b=c")
            .body(())
            .expect("request")
            .into_parts();
        plugin_events::link_followed(ctx, &common_clerk::id(package), &nobody, &parts, "/go");
    };
    follow("clerk", BROWSER);
    follow("clerk", BROWSER);
    follow("clerk", "Googlebot/2.1");
    follow("rival", BROWSER);
    let followed = events(ctx, "link.followed", 2).await;
    assert_eq!(followed.len(), 2, "each once, none of the rival's");
    assert_eq!(followed[0]["path"], "/go");
    assert_eq!(followed[0]["campaign"], "may");
    assert_eq!(followed[0]["referrer"], "news.example");
    assert_eq!(followed[0]["device"], "desktop");

    let all = json!([missing, searches, followed]).to_string();
    for secret in [
        "192.0.2", "Firefox", "ann", "hidden", "0612", "b=c", "secret",
    ] {
        assert!(!all.contains(secret), "{secret}: {all}");
    }
}

/// What the site's script counts: only what a package declared, told to that package alone, from
/// this site's own pages, and without a cookie.
#[corlith_db::test]
async fn what_the_script_counts_reaches_whoever_declared_it(db: Db) {
    let app = common::app_with(db, |builder| {
        builder.settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.plugins.call_timeout_ms = 60_000;
        })
    })
    .await;
    let ctx = app.context();
    common::admin(ctx).await;
    let mut client = common::visitor(&app).await;
    let measures = |page: corlith_http::inertia::Page| page.props["theme"]["measures"].clone();
    assert_eq!(measures(client.inertia_get("/").await.page()), Value::Null);
    hire(ctx, "clerk").await;
    let told = measures(client.inertia_get("/").await.page());
    let partner = json!({"plugin": "clerk", "name": "partner", "what": "clicks",
        "pattern": "partner.example.com"});
    assert_eq!(told[0], partner, "{told}");
    let mut root = common::login(&app, "root").await;
    assert_eq!(measures(root.inertia_get("/").await.page()), Value::Null);

    let found = |plugin: &str, measure: &str, value: u32| json!({"plugin": plugin, "measure": measure, "value": value});
    let count = |path: &str, found: Vec<Value>| json!({"path": path, "found": found});
    let send = |origin: Option<&'static str>, body: Value| {
        let mut request =
            corlith_http::testing::request(axum::http::Method::POST, "/plugins/-/measured")
                .header("content-type", "application/json")
                .header("user-agent", BROWSER);
        if let Some(origin) = origin {
            request = request.header("origin", origin);
        }
        request
            .body(axum::body::Body::from(body.to_string()))
            .expect("request")
    };
    let own = Some("http://localhost:8080");
    let real = count(
        "/about?email=ann@example.com",
        vec![
            found("clerk", "partner", 2),
            found("clerk", "partner", 3),
            found("clerk", "depth", 4_000_000),
            found("clerk", "made_up", 1),
            found("rival", "partner", 1),
        ],
    );
    // From another site, or from nowhere: refused.
    for origin in [None, Some("https://evil.example"), Some("null")] {
        let response = client.send_without_xsrf(send(origin, real.clone())).await;
        assert_eq!(response.status, 403, "{origin:?}");
    }
    let mut fresh = common::visitor(&app).await;
    let response = fresh.send_without_xsrf(send(own, real)).await;
    assert_eq!(response.status, 204);
    assert_eq!(response.header("set-cookie"), None);
    // What may name somebody, and whoever runs the site.
    let letter = count(
        "/letter/ann@example.com",
        vec![found("clerk", "partner", 1)],
    );
    fresh.send_without_xsrf(send(own, letter)).await;
    // No page of the site.
    for path in ["/admin/content", "/%61dmin/content", "/plugins/clerk"] {
        let elsewhere = count(path, vec![found("clerk", "partner", 1)]);
        fresh.send_without_xsrf(send(own, elsewhere)).await;
    }
    // Whoever asks not to be counted: the answer is the same.
    for signal in ["sec-gpc", "dnt"] {
        let mut asks = send(own, count("/asked", vec![found("clerk", "partner", 1)]));
        let one = axum::http::HeaderValue::from_static("1");
        asks.headers_mut().insert(signal, one);
        assert_eq!(fresh.send_without_xsrf(asks).await.status, 204);
    }
    let inside = count("/inside", vec![found("clerk", "partner", 1)]);
    root.send_without_xsrf(send(own, inside)).await;

    let told = events(ctx, "page.measured", 2).await;
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(
        told.iter().all(|event| event["path"] == "/about"),
        "{told:?}"
    );
    let value = |measure: &str| {
        let event = told.iter().find(|event| event["measure"] == measure);
        event.expect("told")["value"].clone()
    };
    assert_eq!((value("partner"), value("depth")), (json!(2), json!(100)));
}

/// What visitors do with a piece is told to the package whose it is and which asks, and the page
/// says so to visitors only.
#[corlith_db::test]
async fn what_visitors_do_with_a_piece_reaches_its_owner(db: Db) {
    let app = common::app_with(db, |builder| {
        builder.settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.plugins.call_timeout_ms = 60_000;
        })
    })
    .await;
    let ctx = app.context();
    common::admin(ctx).await;
    let with_piece = |id: &str, asks: bool| {
        package(id, "1.0.0", |manifest| {
            let asks = if asks {
                "[[hooks]]\nname = \"piece.interacted\"\n\n"
            } else {
                ""
            };
            let more = format!(
                "[[pieces]]\nname = \"desk\"\ntitle = \"Desk\"\ncache = \"page\"\n\n\
                 [[hooks]]\nname = \"{id}.piece\"\n\n{asks}[[routes]]"
            );
            manifest
                .replacen("[[routes]]", &more, 1)
                .replace("\"visits:read\",", "\"visits:read\", \"page:pieces\",")
        })
    };
    install_and_enable(ctx, "clerk", &with_piece("clerk", true)).await;
    install_and_enable(ctx, "rival", &with_piece("rival", false)).await;
    let mut root = common::login(&app, "root").await;
    let placed = |id: &str, plugin: &str| {
        json!({"id": id, "zone": "feature", "title": "",
            "piece": {"kind": "plugin", "plugin": plugin, "name": "desk", "settings": {}}})
    };
    let body = json!({"placements": [placed("front", "clerk"), placed("back", "rival")]});
    let path = "/admin/placements";
    let response = common::send(&mut root, axum::http::Method::PUT, path, body, path).await;
    assert_eq!(response.status, 303);

    let counted = |page: corlith_http::inertia::Page| {
        let zones = match page.props["layout"]["zones"].get("feature") {
            Some(zone) => zone.clone(),
            None => page.props["theme"]["pieces"]["feature"].clone(),
        };
        assert_eq!(zones[0]["plugin"], "clerk", "{zones}");
        (zones[0]["counted"].clone(), zones[1]["counted"].clone())
    };
    let mut client = common::visitor(&app).await;
    let (own, others) = counted(client.inertia_get("/").await.page());
    assert_eq!(own, json!({"piece": "desk", "placement": "front"}));
    assert_eq!(others, Value::Null, "it did not ask");
    let (own, _) = counted(root.inertia_get("/").await.page());
    assert_eq!(own, Value::Null, "whoever runs the site is not counted");

    // On a designed page the piece is one of the parts, and stands where that part does.
    let named = |name: &str| corlith_core::Identifier::new(name).expect("a name");
    let field = corlith_entity::FieldDefinition::new(named("body"), "Body", named("composition"))
        .settings(json!({ "design": true }));
    let subtype = corlith_entity::Subtype::new(named("content"), named("story"), "Story");
    let operator = corlith_kernel::governance::Actor::testing_operator();
    let subtypes = &ctx.entity_access;
    let made = subtypes.create_subtype(&operator, subtype.with_field(field));
    made.await.expect("a type");
    let part = |id: &str, plugin: &str| json!({"kind": "piece", "id": id, "plugin": plugin, "name": "desk", "settings": {}});
    let body =
        json!({"parts": [part("mine", "clerk"), part("yours", "rival")], "design": {"version": 1}});
    let data = corlith_entity::EntityData::new("One")
        .published(true)
        .field("body", body);
    let new = corlith_entity::NewEntity::new(named("content"), named("story"), data);
    let made = corlith_kernel::text::as_site(ctx.entities.create(new, Default::default()));
    let path = format!("/content/{}", made.await.expect("a story").id);
    let parts = |page: corlith_http::inertia::Page| {
        page.props["display"]["items"][0]["values"][0]["parts"].clone()
    };
    let shown = parts(client.inertia_get(&path).await.page());
    let own = json!({"piece": "desk", "placement": "mine"});
    assert_eq!(shown[0]["counted"], own, "{shown}");
    assert_eq!(shown[1]["plugin"], "rival", "{shown}");
    assert_eq!(shown[1]["counted"], Value::Null);
    let shown = parts(root.inertia_get(&path).await.page());
    assert_eq!(shown[0]["counted"], Value::Null, "{shown}");

    let done_with = |plugin: &str, piece: &str, placement: &str, value: u32| {
        json!({"plugin": plugin, "piece": piece, "placement": placement,
            "interaction": "click", "value": value})
    };
    let send = |pieces: Vec<Value>| {
        let body = json!({"path": "/", "pieces": pieces});
        corlith_http::testing::request(axum::http::Method::POST, "/plugins/-/measured")
            .header("content-type", "application/json")
            .header("user-agent", BROWSER)
            .header("origin", "http://localhost:8080")
            .body(Body::from(body.to_string()))
            .expect("request")
    };
    let pieces = vec![
        done_with("clerk", "desk", "front", 1_000_000),
        done_with("clerk", "desk", "front", 2),
        done_with("clerk", "made_up", "front", 1),
        done_with("clerk", "desk", "a <b>", 1),
        done_with("rival", "desk", "back", 1),
    ];
    let response = client.send_without_xsrf(send(pieces)).await;
    assert_eq!(response.status, 204);
    let inside = vec![done_with("clerk", "desk", "inside", 1)];
    root.send_without_xsrf(send(inside)).await;
    let told = events(ctx, "piece.interacted", 1).await;
    assert!(!told.is_empty(), "nothing was told");
    // One minute may have passed between two of them.
    let count: u64 = told
        .iter()
        .filter_map(|event| event["count"].as_u64())
        .sum();
    assert_eq!(count, 20, "{told:?}");
    for event in &told {
        assert_eq!(
            (&event["piece"], &event["placement"]),
            (&json!("desk"), &json!("front"))
        );
        assert_eq!(event["interaction"], "click");
        assert!(event["at"].as_str().expect("at").ends_with(":00Z"));
        assert_eq!(event.as_object().expect("an object").len(), 5, "{event}");
    }
}

/// The short links themselves tell their package, once for each time one leads a visitor on.
#[corlith_db::test]
async fn a_followed_short_link_is_told_once_and_a_refused_one_never(db: Db) {
    let app = common::app_with(db, |builder| {
        builder.clock(ManualClock::fixed()).settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.plugins.call_timeout_ms = 60_000;
        })
    })
    .await;
    let ctx = app.context();
    common::admin(ctx).await;
    for name in ["clerk", "rival"] {
        let package = common_clerk::package(name, "1.0.0", |manifest| {
            manifest.replace("\"visits:read\",", "\"visits:read\", \"links:short\",")
        });
        common_clerk::install_and_enable(ctx, name, &package).await;
    }
    for (package, path, target) in [
        ("clerk", "/go/shoes", "https://partner.example/?key=hidden"),
        // Leads to itself, so nowhere.
        ("clerk", "/go/round", "/go/round"),
        ("rival", "/go/rival", "/x"),
    ] {
        let link = json!({ "path": path, "target": target, "status": 302, "sponsored": false });
        done(ctx, package, json!({ "do": "short_link", "link": link })).await;
    }
    let nothing_waits = || {
        let log = format!("{:?}", ctx.happenings_for_tests());
        assert!(log.contains("waiting: 0"), "{log}");
    };
    let browser = [
        ("user-agent", BROWSER),
        ("referer", "https://news.example/a?b=c"),
    ];
    let mut client = common::visitor(&app).await;
    let mut editor = common::login(&app, "root").await;

    // Sent on, but not a visitor's look: whoever runs the site, and a program.
    let went = look(&mut editor, "/go/shoes", "192.0.2.4", &browser).await;
    assert_eq!(went, StatusCode::FOUND);
    let program = [("user-agent", "Googlebot/2.1")];
    let went = look(&mut client, "/go/shoes", "192.0.2.3", &program).await;
    assert_eq!(went, StatusCode::FOUND);
    nothing_waits();
    // Refused.
    for path in ["/go/round", "/go/none"] {
        let went = look(&mut client, path, "192.0.2.1", &browser).await;
        assert_eq!(went, StatusCode::NOT_FOUND, "{path}");
    }
    // Those were missing addresses, and nobody's link.
    assert!(events(ctx, "link.followed", 0).await.is_empty());

    let followed = "/go/shoes?utm_campaign=may&email=ann@example.com";
    for path in [followed, "/go/rival"] {
        let went = look(&mut client, path, "192.0.2.1", &browser).await;
        assert_eq!(went, StatusCode::FOUND, "{path}");
    }
    let told = events(ctx, "link.followed", 1).await;
    assert_eq!(told.len(), 1, "its own, once: {told:?}");
    let mut event = told[0].clone();
    let at = event.as_object_mut().expect("an event").remove("at");
    assert!(at.is_some_and(|at| at.as_str().is_some_and(|at| at.ends_with(":00Z"))));
    // All of it: no address, browser, account, target or query.
    assert_eq!(
        event,
        json!({ "path": "/go/shoes", "referrer": "news.example", "campaign": "may", "device": "desktop" })
    );

    // One client goes on as often as it likes, and is told of 60 times a minute (two of them were
    // above): it does not fill what waits, and others are told of all the same.
    for turn in 0..80 {
        // They are told in more than one delivery, as they are when this takes a while.
        if turn == 40 {
            plugin_events::deliver(ctx).await;
        }
        let went = look(&mut client, "/go/shoes", "192.0.2.1", &browser).await;
        assert_eq!(went, StatusCode::FOUND);
    }
    look(&mut client, "/go/shoes", "192.0.2.9", &browser).await;
    let told = events(ctx, "link.followed", 60).await;
    assert_eq!(told.len(), 1 + 58 + 1);
}

/// A visitor who was let in past a gate sees the page; no plugin is told what it shows.
#[corlith_db::test]
async fn a_pass_tells_no_plugin_what_is_closed(db: Db) {
    let app = common::app_with(db, |builder| {
        builder.settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.plugins.call_timeout_ms = 60_000;
        })
    })
    .await;
    let ctx = app.context();
    common::admin(ctx).await;
    hire(ctx, "clerk").await;
    let warden = common_clerk::package_of("warden", "warden", "1.0.0", |manifest| manifest);
    common_clerk::install_and_enable(ctx, "warden", &warden).await;
    let item = common::article(ctx, "Members letter", true, None).await;
    let rules = json!([{ "name": "r", "scope": { "subtype": "article" }, "private_link": true,
        "answer": { "show": "teaser", "message": "Closed" } }]);
    let request = corlith_plugin::PluginRequest {
        method: "POST".into(),
        path: "manage".into(),
        body: json!({ "do": "gate", "rules": rules })
            .to_string()
            .into_bytes(),
        principal: corlith_plugin::PluginPrincipal {
            user_id: None,
            permissions: ["plugin.warden.manage".to_owned()].into(),
        },
        ..corlith_plugin::PluginRequest::default()
    };
    let warden = common_clerk::id("warden");
    let set = ctx.plugins.handle_request(&warden, request).await;
    assert_eq!(set.expect("answers").status, 200);
    let link = corlith_kernel::plugin_visitors::gate::private_link(ctx, &warden, "r", 3)
        .await
        .expect("a link");
    let mut guest = common::visitor(&app).await;
    let path = format!("/content/{}", item.id);
    let browser = [("user-agent", BROWSER)];
    let look_at = |status| (status, path.clone());
    let shut = look(&mut guest, &path, "192.0.2.1", &browser).await;
    assert_eq!((shut, path.clone()), look_at(StatusCode::FORBIDDEN));
    guest
        .get(link.strip_prefix("http://localhost:8080").expect("ours"))
        .await;
    let seen = look(&mut guest, &path, "192.0.2.1", &browser).await;
    assert_eq!(seen, StatusCode::OK);
    let visits = told(ctx, 1).await;
    let seen = visits.iter().find(|visit| visit["path"] == path.as_str());
    let seen = seen.unwrap_or_else(|| panic!("told of the page: {visits:?}"));
    assert_eq!(seen.get("item"), None, "{seen}");
}
