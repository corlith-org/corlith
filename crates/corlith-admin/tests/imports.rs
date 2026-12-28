//! The administration's page of imports through HTTP, on every backend: who may see it (the
//! restricted `import.administer`), what it shows, and that a rollback needs a session that
//! confirmed itself a moment ago and is made with that account's rights.

mod common;

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::governance::{AuditEntry, AuditQuery, audit_log};
use corlith_kernel::tools::{self, Flags, Invoker, OperatorKey};
use corlith_kernel::{App, AppContext};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

const DO: Flags = Flags {
    confirmed: true,
    dry_run: false,
};

/// The application with its sessions in the database, as a site has them: a rollback asks there
/// whether somebody ended the one that began it.
async fn app_with_sessions(db: Db) -> App {
    app_with(db, corlith_kernel::AppBuilder::database_sessions).await
}

/// Import one page of another site: the run.
async fn imported(ctx: &AppContext) -> String {
    imported_pages(ctx, &[("Brought", "https://old.example/brought/")]).await
}

/// Import pages of another site, each with its title and its address there: the run.
async fn imported_pages(ctx: &AppContext, pages: &[(&str, &str)]) -> String {
    let items: String = pages
        .iter()
        .enumerate()
        .map(|(at, (title, link))| {
            format!(
                "<item><title>{title}</title><link>{link}</link><content:encoded>Text</content:encoded><wp:post_id>{}</wp:post_id><wp:status>publish</wp:status><wp:post_type>page</wp:post_type></item>",
                at + 1
            )
        })
        .collect();
    let dir = tempfile::tempdir().expect("a directory");
    let file = dir.path().join("export.xml");
    std::fs::write(
        &file,
        format!(r#"<?xml version="1.0"?><rss version="2.0" xmlns:content="http://purl.org/rss/1.0/modules/content/" xmlns:wp="http://wordpress.org/export/1.2/"><channel><title>Old</title><link>https://old.example</link><wp:wxr_version>1.2</wp:wxr_version><wp:base_site_url>https://old.example</wp:base_site_url><wp:base_blog_url>https://old.example</wp:base_blog_url>{items}</channel></rss>"#),
    )
    .expect("a file");
    let map = dir.path().join("map.yaml");
    std::fs::write(&map, "types: { page: { fields: { body: body } } }\n").expect("a file");
    let ran = tools::run(
        ctx,
        &Invoker::operator(&OperatorKey::testing()),
        "import.run",
        json!({ "export_file": file, "map": map }),
        DO,
    )
    .await
    .expect("imported");
    ran.output["run"].as_str().expect("a run").to_owned()
}

/// The state of `run` once it does not work any more.
async fn settled(app: &App, run: &str) -> Value {
    let mut root = login(app, "root").await;
    for _ in 0..200 {
        let shown = page(
            &mut root,
            &format!("/admin/imports/{run}"),
            "Admin/Imports/Show",
        )
        .await;
        if shown.props["run"]["works"] == false {
            return shown.props["run"]["state"].clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("it still works");
}

#[corlith_db::test]
async fn imports_are_shown_to_who_administers_them(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "clerk", &["admin.access", "events.view"]).await;
    user(ctx, "carla", &["clerk"]).await;
    admin(ctx).await;
    let run = imported(ctx).await;
    let show = format!("/admin/imports/{run}");
    let mut carla = login(&app, "carla").await;
    for path in ["/admin/imports", &show] {
        assert_eq!(
            carla.inertia_get(path).await.status,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
    let mut root = login(&app, "root").await;
    let list = page(&mut root, "/admin/imports", "Admin/Imports/Index").await;
    assert_props(&list, &["runs"]);
    assert_eq!(list.props["runs"][0]["id"], json!(run));
    assert_eq!(list.props["runs"][0]["state"], "completed");
    assert_eq!(list.props["runs"][0]["file"], "export.xml");
    let detail = page(&mut root, &show, "Admin/Imports/Show").await;
    assert_props(
        &detail,
        &["run", "messages", "filters", "levels", "first", "next"],
    );
    assert_eq!(
        detail.props["run"]["counts"]["entries of type page"]["new"],
        1
    );
    let filtered = page(
        &mut root,
        &format!("{show}?level=nonsense"),
        "Admin/Imports/Show",
    )
    .await;
    assert_eq!(filtered.props["filters"]["level"], "");
    let none = format!("/admin/imports/{}", uuid::Uuid::now_v7());
    assert_eq!(root.inertia_get(&none).await.status, StatusCode::NOT_FOUND);
}

/// A session somebody took over, and an account without the permission, roll nothing back.
#[corlith_db::test]
async fn a_rollback_needs_a_session_that_confirmed_itself(db: Db) {
    let app = app_with_sessions(db).await;
    let ctx = app.context();
    role(ctx, "clerk", &["admin.access"]).await;
    user(ctx, "carla", &["clerk"]).await;
    admin(ctx).await;
    let run = imported(ctx).await;
    let path = format!("/admin/imports/{run}/rollback");
    let entities = |ctx: &AppContext| {
        let entities = ctx.entities.clone();
        async move {
            let of = corlith_core::Identifier::new("content").expect("name");
            entities
                .query(
                    &corlith_entity::EntityQuery::new(of).with_context(json!({ "kind": "principal", "account": null, "roles": [], "admin": true, "permissions": [] })),
                )
                .await
                .expect("items")
                .items
                .into_iter()
                .filter(|item| item.title == "Brought")
                .count()
        }
    };
    let mut carla = login(&app, "carla").await;
    let refused = carla.inertia_json(Method::POST, &path, &json!({})).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let mut stolen = sign_in(&app, "root").await;
    stolen.inertia_get(&format!("/admin/imports/{run}")).await;
    let refused = stolen.inertia_json(Method::POST, &path, &json!({})).await;
    assert_eq!(refused.status, StatusCode::SEE_OTHER);
    let asked = stolen.follow(&refused, true).await.page();
    assert!(
        asked.props["errors"]["step_up"].is_string(),
        "{:?}",
        asked.props["errors"]
    );
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(entities(ctx).await, 1, "nothing was deleted");
    assert_eq!(settled(&app, &run).await, "completed");

    assert_eq!(step_up(&mut stolen).await.status, StatusCode::FOUND);
    let begun = stolen.inertia_json(Method::POST, &path, &json!({})).await;
    assert_eq!(begun.status, StatusCode::FOUND);
    assert_eq!(settled(&app, &run).await, "rolled_back");
    assert_eq!(entities(ctx).await, 0);
}

/// Each deletion is made with the rights the account has: one that may not delete an item keeps
/// it, and it is said.
#[corlith_db::test]
async fn a_rollback_deletes_what_the_account_may_delete(db: Db) {
    let app = app_with_sessions(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "mover", &["admin.access", "import.administer"]).await;
    user(ctx, "mona", &["mover"]).await;
    let run = imported(ctx).await;
    let mut mona = login(&app, "mona").await;
    let begun = mona
        .inertia_json(
            Method::POST,
            &format!("/admin/imports/{run}/rollback"),
            &json!({}),
        )
        .await;
    assert_eq!(begun.status, StatusCode::FOUND);
    assert_eq!(settled(&app, &run).await, "partly_rolled_back");
    let shown = page(
        &mut mona,
        &format!("/admin/imports/{run}?level=kept"),
        "Admin/Imports/Show",
    )
    .await;
    let kept = shown.props["messages"].to_string();
    assert!(kept.contains("may not delete it"), "{kept}");
}

/// The pages of the import that are still here.
async fn left(ctx: &AppContext) -> usize {
    let mut found = 0;
    for title in ["One", "Two", "Three"] {
        let of = corlith_core::Identifier::new("content").expect("name");
        let query = corlith_entity::EntityQuery::new(of).with_context(json!({
            "kind": "principal", "account": null, "roles": [], "admin": true, "permissions": []
        }));
        let items = ctx.entities.query(&query).await.expect("items").items;
        found += items.iter().filter(|item| item.title == title).count();
    }
    found
}

const THREE: [(&str, &str); 3] = [
    ("One", "https://old.example/one/"),
    ("Two", "https://old.example/two/"),
    ("Three", "https://old.example/three/"),
];

/// A stop after the first page a rollback deletes: `reached` once it stands there, on its way
/// again with `go`.
#[derive(Clone)]
struct Stop {
    reached: Arc<Semaphore>,
    go: Arc<Semaphore>,
}

impl Stop {
    fn after_the_first(ctx: &AppContext) -> Self {
        let stop = Self {
            reached: Arc::new(Semaphore::new(0)),
            go: Arc::new(Semaphore::new(0)),
        };
        let here = stop.clone();
        ctx.hooks.register(
            "entity.content.deleted",
            "test",
            0,
            corlith_core::handler_fn(move |payload: Value| {
                let here = here.clone();
                async move {
                    here.reached.add_permits(1);
                    // Once let go it stays open for the others.
                    drop(here.go.acquire().await.expect("open"));
                    Ok(payload)
                }
            }),
        );
        stop
    }

    async fn reached(&self) {
        let waiting = self.reached.acquire();
        tokio::time::timeout(std::time::Duration::from_secs(30), waiting)
            .await
            .expect("a deletion")
            .expect("open")
            .forget();
    }

    fn go(&self) {
        self.go.add_permits(1);
    }
}

async fn begin(client: &mut TestClient, run: &str) -> TestResponse {
    let path = format!("/admin/imports/{run}/rollback");
    client.inertia_json(Method::POST, &path, &json!({})).await
}

/// The audit records of `action`, oldest first.
async fn records(ctx: &AppContext, action: &str) -> Vec<AuditEntry> {
    let query = AuditQuery {
        action: Some(action.to_owned()),
        limit: 100,
        ..AuditQuery::default()
    };
    let mut entries = audit_log(ctx, &query).await.expect("the log").entries;
    entries.reverse();
    entries
}

/// The records of `action` that are `wanted`, once there are `count`, or those there are after ten
/// seconds: what is recorded of a change comes a moment after it can be seen, and the record of an
/// item waits for the job of every minute when the gate was busy, which does not run here.
async fn records_of(
    ctx: &AppContext,
    action: &str,
    count: usize,
    wanted: impl Fn(&AuditEntry) -> bool,
) -> Vec<AuditEntry> {
    let mut found = Vec::new();
    for _ in 0..100 {
        corlith_kernel::revisions::carry_out(ctx)
            .await
            .expect("carried");
        found = records(ctx, action).await;
        found.retain(&wanted);
        if found.len() >= count {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    found
}

/// Seventy-sixth review BQ2: a rollback ends in the middle once the account may not do it, or the
/// credentials of the session that began it are no longer good; and that it ended is recorded.
/// So it does when somebody ends the one session that began it (seventy-seventh review BR4).
/// Signing out in that browser alone ends no credentials, so the work goes on.
#[corlith_db::test]
async fn a_rollback_ends_with_the_right_and_the_session_it_was_begun_with(db: Db) {
    let app = app_with_sessions(db.clone()).await;
    let ctx = app.context();
    admin(ctx).await;
    let gate = corlith_auth::testing::authorized;
    let held = [
        "admin.access",
        "import.administer",
        "redirects.administer",
        "content.view_published",
        "content.page.edit_any",
        "content.page.delete_any",
    ];
    for what in [
        "right",
        "blocked",
        "one session",
        "sessions",
        "password",
        "signed out",
    ] {
        let name = format!("m{}", what.replace(' ', ""));
        role(ctx, &name, &held).await;
        let mona = user(ctx, &name, &[&name]).await;
        let run = imported_pages(ctx, &THREE).await;
        assert_eq!(left(ctx).await, 3, "{what}");
        let mut client = login(&app, &name).await;
        let stop = Stop::after_the_first(ctx);
        let begun = begin(&mut client, &run).await;
        assert_eq!(begun.status, StatusCode::FOUND, "{what}: {}", begun.text());
        stop.reached().await;
        match what {
            "right" => ctx
                .roles
                .set_permissions(&gate(), &name, ["admin.access", "content.page.delete_any"])
                .await
                .expect("taken away"),
            "blocked" => {
                let blocked = corlith_auth::UserUpdate {
                    status: Some(corlith_auth::UserStatus::Blocked),
                    ..corlith_auth::UserUpdate::default()
                };
                let done = ctx.users.update(&gate(), mona.id, blocked).await;
                done.map(drop).expect("blocked");
            }
            "one session" => {
                let (stored, _) =
                    corlith_http::session::stored_sessions(&db, mona.id, "none", 1_000)
                        .await
                        .expect("read");
                assert_eq!(stored.len(), 1);
                let by = corlith_kernel::governance::Actor::testing_operator();
                let one = Some(stored[0].key.as_str());
                corlith_kernel::governance::accounts::end_sessions(ctx, &by, mona.id, one)
                    .await
                    .expect("ended");
            }
            "sessions" => {
                let ended = ctx.users.end_sessions(&gate(), mona.id).await;
                ended.map(drop).expect("ended");
            }
            "password" => {
                let new = "another horse battery staple";
                let changed = ctx.users.set_password(&gate(), mona.id, new).await;
                changed.expect("changed");
            }
            _ => {
                let out = client
                    .inertia_json(Method::POST, "/logout", &json!({}))
                    .await;
                assert!(out.status.is_redirection(), "{}", out.text());
            }
        }
        stop.go();
        let state = settled(&app, &run).await;
        let ends = records_of(ctx, "import.rollback", 2, |entry| entry.target == run).await;
        let phases: Vec<&Value> = ends.iter().map(|entry| &entry.summary["phase"]).collect();
        assert_eq!(phases, ["started", "completed"], "{what}");
        assert!(ends.iter().all(|entry| entry.actor_name == name), "{what}");
        let end = &ends[1].summary;
        assert_eq!(end["state"], state, "{what}");
        if what == "signed out" {
            assert_eq!(state, "rolled_back");
            assert_eq!(left(ctx).await, 0);
            assert!(end.get("ended_early").is_none(), "{end}");
            continue;
        }
        assert_eq!(state, "partly_rolled_back", "{what}");
        assert_eq!(left(ctx).await, 2, "{what}");
        assert_eq!(end["deleted"]["entry"], 1, "{what}: {end}");
        let why = end["ended_early"].as_str().expect("why").to_owned();
        assert!(!why.is_empty(), "{what}");
        // The page says it too.
        let mut root = login(&app, "root").await;
        let path = format!("/admin/imports/{run}?level=kept");
        let shown = page(&mut root, &path, "Admin/Imports/Show").await;
        let kept = shown.props["messages"].to_string();
        assert!(kept.contains("ended early"), "{what}: {kept}");
        // Whoever may do it finishes it.
        assert_eq!(begin(&mut root, &run).await.status, StatusCode::FOUND);
        assert_eq!(settled(&app, &run).await, "rolled_back", "{what}");
        assert_eq!(left(ctx).await, 0, "{what}");
    }
}

/// BQ7: each deletion of a rollback begun in the admin is recorded as the person's, with their
/// session, between the records of its beginning and its end; and of two begun at once through the page one works.
#[corlith_db::test]
async fn a_rollback_is_one_and_every_deletion_names_who_made_it(db: Db) {
    let app = app_with_sessions(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let run = imported_pages(ctx, &THREE).await;
    let redirects = records(ctx, "redirect.delete").await.len();
    let stop = Stop::after_the_first(ctx);
    let mut one = login(&app, "root").await;
    let mut other = login(&app, "root").await;
    let (first, second) = tokio::join!(begin(&mut one, &run), begin(&mut other, &run));
    stop.reached().await;
    let begun = [&first, &second]
        .iter()
        .filter(|answer| answer.status == StatusCode::FOUND)
        .count();
    assert_eq!(begun, 1, "{} {}", first.text(), second.text());
    let third = begin(&mut other, &run).await;
    assert_eq!(third.status, StatusCode::CONFLICT, "{}", third.text());
    stop.go();
    assert_eq!(settled(&app, &run).await, "rolled_back");
    assert_eq!(left(ctx).await, 0);
    let phases: Vec<Value> = records_of(ctx, "import.rollback", 2, |_| true)
        .await
        .iter()
        .map(|entry| entry.summary["phase"].clone())
        .collect();
    assert_eq!(phases, ["started", "completed"]);
    let addresses = records(ctx, "redirect.delete").await.split_off(redirects);
    assert_eq!(addresses.len(), 3);
    let items = records_of(ctx, "content.delete", 3, |_| true).await;
    assert_eq!(items.len(), 3);
    for entry in addresses.iter().chain(&items) {
        assert_eq!(
            (entry.actor_kind.as_str(), entry.actor_name.as_str()),
            ("user", "root"),
            "{entry:?}"
        );
        assert!(entry.session.is_some(), "{entry:?}");
    }
}

/// BQ7: neither a person's token nor an agent's begins a rollback at the page's address.
#[corlith_db::test]
async fn no_token_rolls_an_import_back(db: Db) {
    use corlith_kernel::governance::{Actor, agents, api_tokens};
    let app = app_with(db, |builder| {
        builder.settings(|settings| settings.api.enabled = true)
    })
    .await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let run = imported(ctx).await;
    let by = Actor::testing_operator();
    let new = agents::NewAgent {
        name: "roots-helper".to_owned(),
        owner: root.id,
        budgets: agents::Budgets::default(),
    };
    let helper = agents::create(ctx, &by, new).await.expect("an agent");
    let scopes = vec!["admin.access".to_owned(), "import.administer".to_owned()];
    let new = api_tokens::NewToken {
        owner: root.id,
        name: "own".to_owned(),
        scopes: Some(scopes.clone()),
        expires_in_days: None,
    };
    let own = api_tokens::create(ctx, &by, new).await.expect("a token");
    let new = agents::NewAgentToken {
        name: "worker".to_owned(),
        scopes,
        expires_in_days: None,
    };
    let agents_own = agents::create_token(ctx, &by, helper.id, new)
        .await
        .expect("a token");
    let tokens = [own, agents_own].map(|made| made.token.expose().to_owned());
    let path = format!("/admin/imports/{run}/rollback");
    for token in &tokens {
        let request = || {
            Request::builder()
                .method(Method::POST)
                .uri(&path)
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .expect("a request")
        };
        // The token works, where tokens do.
        let me = Request::builder()
            .uri("/api/v1/me")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .expect("a request");
        let mut program = visitor(&app).await;
        assert_eq!(program.send_without_xsrf(me).await.status, StatusCode::OK);
        // Without the page's own mark, and with it: the page sees nobody signed in.
        for answer in [
            TestClient::new(app.router())
                .send_without_xsrf(request())
                .await,
            program.send(request()).await,
        ] {
            assert!(
                !answer.status.is_success()
                    && answer.location().is_none_or(|to| to.starts_with("/login")),
                "{} {:?}",
                answer.status,
                answer.location()
            );
        }
    }
    assert!(records(ctx, "import.rollback").await.is_empty());
    assert_eq!(settled(&app, &run).await, "completed");
}

/// The answer without what differs between any two requests, and between the two numbers asked.
fn plain(answer: &TestResponse, number: &str) -> (StatusCode, Vec<(String, String)>, String) {
    let headers = answer
        .headers
        .iter()
        .filter(|(name, _)| !matches!(name.as_str(), "set-cookie" | "content-security-policy"))
        .map(|(name, value)| {
            let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
            (name.to_string(), value.replace(number, "N"))
        })
        .filter(|(name, _)| name != "x-request-id")
        .collect();
    let mut body = answer.text().replace(number, "N");
    while let Some(at) = body.find("nonce=\"") {
        let from = at + "nonce=\"".len();
        let to = body[from..].find('"').expect("an end") + from;
        body.replace_range(at..=to, "");
    }
    (answer.status, headers, body)
}

/// Exploit (seventy-sixth review BQ1): a number kept for an entry that is hidden here answered 404
/// where one that nobody kept got the page, so counting told which entries were held back.
#[corlith_db::test]
async fn a_kept_number_of_a_hidden_entry_answers_as_if_none_were_kept(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let made = send(
        &mut root,
        Method::POST,
        "/admin/content/content/new/article",
        json!({
            "title": "Shop", "published": true, "fields": { "body": "Text" },
            "path": { "alias": "/shop", "manual": true },
        }),
        "/admin/content/content/new/article",
    )
    .await;
    assert_eq!(made.status, StatusCode::FOUND, "{}", made.text());
    imported_pages(
        ctx,
        &[
            ("One", "https://old.example/?p=777100001"),
            ("Two", "https://old.example/shop?p=777200001"),
        ],
    )
    .await;
    let mut anyone = visitor(&app).await;
    for path in ["/?p=777100001", "/shop?p=777200001"] {
        assert!(anyone.get(path).await.location().is_some(), "{path}: kept");
    }
    for title in ["One", "Two"] {
        let query = corlith_entity::EntityQuery::new(
            corlith_core::Identifier::new("content").expect("name"),
        )
        .with_context(json!({
            "kind": "principal", "account": null, "roles": [], "admin": true,
            "permissions": []
        }));
        let items = ctx.entities.query(&query).await.expect("items").items;
        let item = items.iter().find(|item| item.title == title).expect(title);
        tools::run(
            ctx,
            &Invoker::operator(&OperatorKey::testing()),
            "content.unpublish",
            json!({ "type": "page", "id": item.id }),
            DO,
        )
        .await
        .expect("hidden");
    }
    for (hidden, none) in [
        ("/?p=777100001", "/?p=888100001"),
        ("/shop?p=777200001", "/shop?p=888200001"),
        ("/none?p=777100001", "/none?p=888100001"),
    ] {
        // So long that no id or digest in a page has one by chance.
        let number = |path: &'static str| path.rsplit_once('=').expect("a number").1;
        let (kept, free) = (number(hidden), number(none));
        // The first page of each fills the page cache.
        anyone.get(none).await;
        let (a, b) = (anyone.get(hidden).await, anyone.get(none).await);
        assert_eq!(plain(&a, kept), plain(&b, free), "{hidden}");
        let (a, b) = (
            anyone.inertia_get(hidden).await,
            anyone.inertia_get(none).await,
        );
        assert_eq!(plain(&a, kept), plain(&b, free), "{hidden}, as a visit");
    }
    assert_eq!(anyone.get("/shop?p=777200001").await.status, StatusCode::OK);
}

/// With sessions kept in memory no table says whether one was ended, and a rollback asks none
/// (eighty-fifth review, beside CB1).
#[corlith_db::test]
async fn a_rollback_runs_with_sessions_kept_in_memory(db: Db) {
    let app = app_with(db, corlith_kernel::AppBuilder::memory_sessions).await;
    let ctx = app.context();
    admin(ctx).await;
    let run = imported_pages(ctx, &THREE).await;
    assert_eq!(left(ctx).await, 3);
    let mut root = login(&app, "root").await;
    let begun = begin(&mut root, &run).await;
    assert_eq!(begun.status, StatusCode::FOUND, "{}", begun.text());
    settled(&app, &run).await;
    assert_eq!(left(ctx).await, 0);
}
