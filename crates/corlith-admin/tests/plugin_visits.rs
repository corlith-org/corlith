//! Page views as plugins are told of them (`page.viewed`, interface 0.3), on the site's real
//! pages with a real guest that keeps what it is told.

mod common;
#[path = "../../corlith-kernel/tests/common_clerk/mod.rs"]
mod common_clerk;

use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::StatusCode;
use common_clerk::{done, hire};
use corlith_cache::ManualClock;
use corlith_db::Db;
use corlith_db::sea_query::Query;
use corlith_http::testing::{TestClient, get};
use corlith_kernel::AppContext;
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
