//! The media library and content metadata as plugins reach them (interface 0.3), through a real
//! guest: private files, limits and shares per package; addresses and redirects that are never
//! taken from another item; and nothing past review.

use corlith_core::Identifier;
use std::collections::BTreeSet;

use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query as Sql};
use corlith_entity::{EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::EntityEdit;
use corlith_kernel::governance::Actor;
use corlith_kernel::governance::plugins::{disable, uninstall};
use corlith_kernel::jobs::JobFilter;
use corlith_kernel::plugin_kept::keep;
use corlith_kernel::stages::{self, StageSet};
use corlith_kernel::{App, AppContext};
use serde_json::{Value, json};

mod common_clerk;
use common_clerk::*;

async fn library(db: Db, share: u64) -> App {
    let app = app_with(db, move |builder| {
        builder.settings(move |settings| {
            settings.media = serde_json::from_value(json!({
                "upload": { "max_bytes": 1024, "allowed_types": ["text/plain"] },
            }))
            .expect("media settings");
            settings.plugins.quotas.max_media_bytes = share;
        })
    })
    .await;
    for name in ["clerk", "rival"] {
        hire(app.context(), name).await;
    }
    app
}

fn save(name: &str, text: &str, private: bool) -> Value {
    json!({"do": "media_save", "bytes": text.as_bytes(),
        "file": {"name": name, "alt": "A list", "private": private}})
}

fn get(id: &Value) -> Value {
    json!({"do": "media_get", "id": id})
}

/// The clerk's package with `media:public` in place of `media:read`.
fn shows_only(name: &str, version: &str) -> Vec<u8> {
    package(name, version, |manifest| {
        manifest.replace("\"media:read\"", "\"media:public\"")
    })
}

#[corlith_db::test]
async fn media_public_never_reaches_a_private_file(db: Db) {
    let app = library(db, 10_000).await;
    let ctx = app.context();
    install_and_enable(ctx, "frames", &shows_only("frames", "1.0.0")).await;
    let open = done(ctx, "clerk", save("prices.txt", "one, two", false)).await;
    let theirs = done(ctx, "clerk", save("orders.txt", "three", true)).await;
    let own = done(ctx, "frames", save("notes.txt", "four", true)).await;

    let seen = done(ctx, "frames", get(&open["id"])).await;
    assert_eq!(seen["name"], "prices.txt");
    let read = |id: &Value| json!({"do": "media_read", "id": id});
    for private in [&theirs["id"], &own["id"]] {
        assert_eq!(done(ctx, "frames", get(private)).await, Value::Null);
        assert_eq!(refused(ctx, "frames", read(private)).await, "not_found");
    }
    let page = done(ctx, "frames", json!({"do": "media_query", "query": {}})).await;
    let items = page["items"].as_array().expect("items");
    assert_eq!(items.len(), 1, "{page}");
    assert_eq!(items[0]["id"], open["id"]);
}

/// A picture that only a draft shows says what is coming, public as its file is.
#[corlith_db::test]
async fn media_public_leaves_out_what_only_closed_items_show(db: Db) {
    let app = library(db, 10_000).await;
    let ctx = app.context();
    install_and_enable(ctx, "frames", &shows_only("frames", "1.0.0")).await;
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("report"), "Report")
                .with_field(FieldDefinition::new(name("paper"), "Paper", name("file"))),
        )
        .await
        .expect("subtype");
    let mut files = Vec::new();
    for named in ["draft.txt", "both.txt", "open.txt", "unused.txt"] {
        files.push(done(ctx, "clerk", save(named, named, false)).await["id"].clone());
    }
    // Who may attach files nobody owns.
    let authorized = corlith_auth::testing::authorized();
    let new = corlith_auth::NewUser::new("root", "root@example.com", "correct horse battery");
    let root = ctx.users.create(&authorized, new).await.expect("user").id;
    ctx.users
        .assign_roles(&authorized, root, ["administrator"])
        .await
        .expect("roles");
    let root = ctx.access.principal_for(Some(root)).await.expect("reads");
    let show = async |file: &Value, published: bool| {
        let fields = json!({ "paper": { "file_id": file } });
        let data = EntityEdit {
            title: "Report".into(),
            published,
            fields: fields.as_object().cloned().expect("an object"),
        };
        ctx.entity_access
            .create(&root, name("content"), name("report"), data)
            .await
            .expect("created");
    };
    show(&files[0], false).await;
    show(&files[1], false).await;
    show(&files[1], true).await;
    show(&files[2], true).await;
    let seen = async |who: &str| -> BTreeSet<String> {
        let page = done(ctx, who, json!({"do": "media_query", "query": {}})).await;
        let items = page["items"].as_array().expect("items").clone();
        let names = items
            .iter()
            .map(|item| item["name"].as_str().expect("name"));
        names.map(str::to_owned).collect()
    };
    let open = ["both.txt", "open.txt", "unused.txt"].map(str::to_owned);
    assert_eq!(seen("frames").await, BTreeSet::from(open));
    assert_eq!(seen("rival").await.len(), 4, "media:read is told of all");
    assert_eq!(done(ctx, "frames", get(&files[0])).await, Value::Null);
    let read = json!({"do": "media_read", "id": files[0]});
    assert_eq!(refused(ctx, "frames", read).await, "not_found");
    // The three it sees fill a page, and nothing says that there is a fourth.
    let page = |limit: u32, cursor: &Value| json!({"do": "media_query", "query": {"limit": limit, "cursor": cursor}});
    let all = done(ctx, "frames", page(3, &Value::Null)).await;
    assert_eq!(all["items"].as_array().expect("items").len(), 3);
    assert_eq!(all["next"], Value::Null);
    let first = done(ctx, "frames", page(1, &Value::Null)).await;
    // Where it goes on is a secret, or any id could be tried as a place to look below.
    let next = first["next"].as_str().expect("two more");
    assert!(next.starts_with("on."), "{next}");
    let second = done(ctx, "frames", page(2, &first["next"])).await;
    let ids = |page: &Value| -> Vec<Value> {
        let items = page["items"].as_array().expect("items");
        items.iter().map(|item| item["id"].clone()).collect()
    };
    assert_eq!([ids(&first), ids(&second)].concat(), ids(&all));
    assert_eq!(second["next"], Value::Null);
    let made_up = json!(uuid::Uuid::now_v7());
    for place in [
        &made_up,
        &files[0],
        &first["items"][0]["id"],
        &json!("on.00"),
    ] {
        let tried = refused(ctx, "frames", page(1, place)).await;
        assert_eq!(tried, "invalid", "{place}");
    }
    // With media:read, which is told of every file, it is the last one's id.
    let known = done(ctx, "rival", page(1, &Value::Null)).await;
    assert_eq!(known["next"], known["items"][0]["id"]);
    done(ctx, "rival", page(1, &made_up)).await;
    // Nor does the change of what it says of a file.
    let change = |id: &Value| json!({"do": "media_update", "id": id, "patch": {}});
    assert_eq!(refused(ctx, "frames", change(&files[0])).await, "not_found");
    assert_eq!(done(ctx, "frames", change(&files[2])).await["id"], files[2]);
    done(ctx, "rival", change(&files[0])).await;
}

/// Which file is held how, as the library records it.
async fn hold(ctx: &AppContext, file: &Value, by: uuid::Uuid, kind: &str, field: &str) {
    let file = uuid::Uuid::parse_str(file.as_str().expect("an id")).expect("an id");
    ctx.db
        .execute(
            &Sql::insert()
                .into_table("file_references")
                .columns(["file_id", "entity_id", "entity_type", "field_name"])
                .values([file.into(), by.into(), kind.into(), field.into()])
                .expect("a row")
                .to_owned(),
        )
        .await
        .expect("held");
}

/// A name in a text, a working copy and an earlier version hold a file as a field does.
#[corlith_db::test]
async fn media_public_leaves_out_what_closed_texts_and_versions_name(db: Db) {
    let app = library(db, 10_000).await;
    let ctx = app.context();
    install_and_enable(ctx, "frames", &shows_only("frames", "1.0.0")).await;
    subtype(ctx, "report").await;
    let mut files = Vec::new();
    for named in ["n", "c", "u", "d", "r", "open", "logo"] {
        let file = done(ctx, "clerk", save(&format!("{named}.txt"), named, false)).await;
        files.push(file["id"].clone());
    }
    let report = async |text: &str, published: bool| {
        let data = EntityData::new("Report")
            .published(published)
            .field("body", json!(text));
        let new = NewEntity::new(name("content"), name("report"), data);
        let made = ctx.entities.create(new, RevisionMeta::default()).await;
        made.expect("created").id
    };
    let draft = report("Soon", false).await;
    let shows = report(
        &format!("/files/{}/open.txt", files[5].as_str().expect("an id")),
        true,
    )
    .await;
    for (at, by, kind, field) in [
        (0, draft, "content", "~named"),
        (1, draft, "content", "~cited"),
        (2, draft, "content", "~undecided"),
        (3, uuid::Uuid::now_v7(), "~working_copy", "~draft"),
        (4, uuid::Uuid::now_v7(), "~revision", "~revision"),
        // An open text shows it, whatever else holds it.
        (5, uuid::Uuid::now_v7(), "~revision", "~revision"),
        (6, uuid::Uuid::now_v7(), "~config", "~kept"),
    ] {
        hold(ctx, &files[at], by, kind, field).await;
    }
    let known = Sql::select()
        .column("field_name")
        .from("file_references")
        .and_where(Expr::col("entity_id").eq(shows))
        .to_owned();
    let known: Vec<(String,)> = ctx.db.fetch_all(&known).await.expect("reads");
    if known.is_empty() {
        hold(ctx, &files[5], shows, "content", "~named").await;
    }
    let found = done(ctx, "frames", json!({"do": "media_query", "query": {}})).await;
    let names: Vec<_> = found["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["name"].as_str().expect("a name"))
        .collect();
    assert_eq!(names, ["logo.txt", "open.txt"]);
}

/// Nor does it tell of a file that is only in a part of an open page kept back from visitors.
#[corlith_db::test]
async fn media_public_leaves_out_what_only_a_kept_part_shows(db: Db) {
    let app = library(db, 10_000).await;
    let ctx = app.context();
    install_and_enable(ctx, "frames", &shows_only("frames", "1.0.0")).await;
    let body = FieldDefinition::new(name("body"), "Body", name("composition"))
        .settings(json!({ "design": true }));
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("landing"), "Landing").with_field(body),
        )
        .await
        .expect("subtype");
    let mut files = Vec::new();
    for named in ["kept.txt", "open.txt"] {
        files.push(done(ctx, "clerk", save(named, named, false)).await["id"].clone());
    }
    // A picture part takes pictures only; what is in the file does not matter here.
    let pictures = Sql::update()
        .table("files")
        .value("mime", "image/png")
        .to_owned();
    ctx.db.execute(&pictures).await.expect("written");
    let parts = json!([
        { "kind": "image", "id": "kept", "file": files[0], "alt": "Soon" },
        { "kind": "image", "id": "open", "file": files[1], "alt": "Now" },
    ]);
    let page = |design: Value| {
        EntityData::new("Landing")
            .published(true)
            .field("body", json!({ "parts": parts, "design": design }))
    };
    let kept = json!({ "kept": { "conditions": { "signed_in": true } } });
    let kept = page(json!({ "version": 1, "parts": kept }));
    let new = NewEntity::new(name("content"), name("landing"), kept);
    let made = ctx.entities.create(new, RevisionMeta::default());
    let made = corlith_kernel::text::as_site(made).await.expect("created");
    let told = async || -> BTreeSet<String> {
        let found = done(ctx, "frames", json!({"do": "media_query", "query": {}})).await;
        let items = found["items"].as_array().expect("items");
        let names = items.iter().map(|item| item["name"].as_str());
        names.map(|name| name.expect("a name").to_owned()).collect()
    };
    assert_eq!(told().await, BTreeSet::from(["open.txt".to_owned()]));

    // Shown to everybody, it is told of.
    let open = page(json!({ "version": 1 }));
    let saved = ctx
        .entities
        .update(made.id, made.revision_id, open, RevisionMeta::default());
    corlith_kernel::text::as_site(saved).await.expect("saved");
    let both = BTreeSet::from(["kept.txt".to_owned(), "open.txt".to_owned()]);
    assert_eq!(told().await, both);
}

/// The system clock, which can be told to go on by [`Self::STEP`] each time it is read.
#[derive(Debug, Default)]
struct Hasty {
    /// How many seconds pass each time somebody asks.
    steps: std::sync::atomic::AtomicU32,
    ahead: std::sync::atomic::AtomicU32,
}

impl Hasty {
    const STEP: std::time::Duration = std::time::Duration::from_secs(1);
}

impl corlith_cache::Clock for Hasty {
    fn now(&self) -> chrono::DateTime<chrono::Utc> {
        corlith_cache::SystemClock.now()
    }

    fn monotonic(&self) -> std::time::Duration {
        use std::sync::atomic::Ordering::SeqCst;
        let steps = self.steps.load(SeqCst);
        let ahead = self.ahead.fetch_add(steps, SeqCst) + steps;
        corlith_cache::SystemClock.monotonic() + Self::STEP * ahead
    }
}

/// A query that takes long ends in time, and the next goes on where it stopped.
#[corlith_db::test]
async fn media_public_gets_past_closed_files_that_take_long(db: Db) {
    let clock = std::sync::Arc::new(Hasty::default());
    let app = app_with(db, |builder| {
        builder.clock(clock.clone()).settings(|settings| {
            settings.media = serde_json::from_value(json!({
                "upload": { "max_bytes": 1024, "allowed_types": ["text/plain"] },
            }))
            .expect("media settings");
            settings.plugins.call_timeout_ms = 20_000;
        })
    })
    .await;
    let ctx = app.context();
    hire(ctx, "clerk").await;
    install_and_enable(ctx, "frames", &shows_only("frames", "1.0.0")).await;
    let old = done(ctx, "clerk", save("old.txt", "old", false)).await;
    for at in 0..12 {
        let file = done(ctx, "clerk", save("closed.txt", &format!("{at}"), false)).await;
        let by = uuid::Uuid::now_v7();
        hold(ctx, &file["id"], by, "~revision", "~revision").await;
    }
    clock.steps.store(1, std::sync::atomic::Ordering::SeqCst);
    let ask =
        |cursor: &Value| json!({"do": "media_query", "query": {"limit": 20, "cursor": cursor}});
    let mut page = done(ctx, "frames", ask(&Value::Null)).await;
    assert_eq!(page["items"], json!([]), "cut off");
    assert!(page["next"].is_string(), "{page}");
    let (mut asked, mut found) = (1, Vec::new());
    while page["next"].is_string() && asked < 20 {
        page = done(ctx, "frames", ask(&page["next"])).await;
        found.extend(page["items"].as_array().expect("items").clone());
        asked += 1;
    }
    let found: Vec<_> = found.iter().map(|item| &item["id"]).collect();
    assert_eq!(found, [&old["id"]], "after {asked}: {page}");
    assert_eq!(page["next"], Value::Null);

    // Late, it says that it goes on also after the last file there is: else the end would tell
    // whether an older closed one is found by the same words.
    clock.steps.store(6, std::sync::atomic::Ordering::SeqCst);
    let words = |cursor: &Value| {
        json!({"do": "media_query", "query":
            {"limit": 20, "search": "old", "cursor": cursor}})
    };
    let last = done(ctx, "frames", words(&Value::Null)).await;
    assert_eq!(last["items"][0]["id"], old["id"], "{last}");
    assert!(last["next"].is_string(), "{last}");
    let end = done(ctx, "frames", words(&last["next"])).await;
    assert_eq!((&end["items"], &end["next"]), (&json!([]), &Value::Null));
}

/// However many closed files stand in a row, no cursor names one.
#[corlith_db::test]
async fn media_public_passes_over_many_closed_files_in_silence(db: Db) {
    let app = library(db, 10_000).await;
    let ctx = app.context();
    install_and_enable(ctx, "frames", &shows_only("frames", "1.0.0")).await;
    let old = done(ctx, "clerk", save("old.txt", "old", false)).await;
    let mut closed = BTreeSet::new();
    // Written past the plugin, whose time for calls they would use up.
    let like = done(ctx, "clerk", save("secret.txt", "s", false)).await;
    let like = uuid::Uuid::parse_str(like["id"].as_str().expect("an id")).expect("an id");
    for _ in 0..320 {
        let id = uuid::Uuid::now_v7();
        let columns = [
            "backend",
            "size",
            "sha256",
            "mime",
            "filename",
            "visibility",
            "status",
            "created_at",
            "updated_at",
        ];
        let mut copy = Sql::select();
        copy.expr(Expr::val(id))
            .expr(Expr::val(format!("copy/{id}")))
            .columns(columns)
            .from("files")
            .and_where(Expr::col("id").eq(like));
        let mut insert = Sql::insert();
        insert
            .into_table("files")
            .columns(["id", "storage_key"].into_iter().chain(columns))
            .select_from(copy)
            .expect("as many");
        ctx.db.execute(&insert).await.expect("a file");
        closed.insert(id.to_string());
    }
    closed.insert(like.to_string());
    for id in &closed {
        let by = uuid::Uuid::now_v7();
        hold(ctx, &json!(id), by, "~revision", "~revision").await;
    }
    let ask = |search: &str, cursor: &Value| json!({"do": "media_query", "query": {"limit": 1, "search": search, "cursor": cursor}});
    let first = done(ctx, "frames", ask("", &Value::Null)).await;
    assert_eq!(first["items"], json!([]));
    let next = first["next"].as_str().expect("it goes on");
    assert!(!closed.contains(next) && next.starts_with("on."), "{next}");
    assert_eq!(
        refused(ctx, "frames", ask("secret", &first["next"])).await,
        "invalid",
        "another query's"
    );
    let second = done(ctx, "frames", ask("", &first["next"])).await;
    assert_eq!(second["items"][0]["id"], old["id"], "{second}");
    assert_eq!(second["next"], Value::Null);
    // With few of them left, a search for their name says nothing at all.
    let mut last = Vec::new();
    for id in closed.iter().skip(5) {
        last.push(uuid::Uuid::parse_str(id).expect("an id"));
    }
    ctx.db
        .execute(
            &Sql::delete()
                .from_table("files")
                .and_where(Expr::col("id").is_in(last))
                .to_owned(),
        )
        .await
        .expect("deleted");
    let silent = done(ctx, "frames", ask("secret", &Value::Null)).await;
    assert_eq!(
        (&silent["items"], &silent["next"]),
        (&json!([]), &Value::Null)
    );
    let known = done(ctx, "clerk", ask("secret", &Value::Null)).await;
    assert_ne!(known["next"], Value::Null);
}

/// Less than was granted needs no new consent, and what was granted is not kept.
#[corlith_db::test]
async fn an_update_to_media_public_runs_at_once_and_sees_less(db: Db) {
    let app = library(db, 10_000).await;
    let ctx = app.context();
    let own = done(ctx, "clerk", save("orders.txt", "three", true)).await;
    assert_eq!(done(ctx, "clerk", get(&own["id"])).await, own);
    corlith_kernel::governance::plugins::install(
        ctx,
        &Actor::testing_operator(),
        &shows_only("clerk", "1.1.0"),
    )
    .await
    .expect("installs");
    let running = ctx.plugins.manager().running_manifest(&id("clerk"));
    assert_eq!(running.expect("runs").version.to_string(), "1.1.0");
    assert_eq!(done(ctx, "clerk", get(&own["id"])).await, Value::Null);
}

#[corlith_db::test]
async fn a_private_file_exists_only_for_the_package_that_saved_it(db: Db) {
    let app = library(db, 10_000).await;
    let ctx = app.context();
    let open = done(ctx, "clerk", save("prices.txt", "one, two", false)).await;
    let shut = done(ctx, "clerk", save("orders.txt", "three", true)).await;
    assert_eq!(open["mime"], "text/plain");
    assert_eq!(open["kind"], "document");
    assert_eq!(open["alt"], "A list");
    assert!(
        open["url"]
            .as_str()
            .is_some_and(|url| url.starts_with("/files/"))
    );
    assert_eq!(
        (&shut["url"], &shut["private"]),
        (&Value::Null, &json!(true))
    );

    assert_eq!(done(ctx, "clerk", get(&shut["id"])).await, shut);
    assert_eq!(done(ctx, "rival", get(&shut["id"])).await, Value::Null);
    let seen = done(ctx, "rival", get(&open["id"])).await;
    assert_eq!(seen["name"], "prices.txt");
    assert_eq!(
        seen["alt"], "",
        "what another package says of it is its own"
    );
    let list = |query: Value| json!({"do": "media_query", "query": query});
    let names = |page: Value| -> Vec<String> {
        page["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|item| item["name"].as_str().expect("name").to_owned())
            .collect()
    };
    let mine = done(ctx, "clerk", list(json!({}))).await;
    assert_eq!(names(mine), ["orders.txt", "prices.txt"]);
    let theirs = done(ctx, "rival", list(json!({}))).await;
    assert_eq!(names(theirs), ["prices.txt"]);
    for (query, found) in [
        (json!({"search": "PRICE"}), 1),
        (json!({"search": "%"}), 0),
        (json!({"kind": "document"}), 2),
        (json!({"kind": "image"}), 0),
    ] {
        let page = done(ctx, "clerk", list(query.clone())).await;
        assert_eq!(names(page).len(), found, "{query}");
    }
    let first = done(ctx, "clerk", list(json!({"limit": 1}))).await;
    let next = list(json!({"limit": 1, "cursor": first["next"]}));
    let second = done(ctx, "clerk", next).await;
    assert_eq!(names(second.clone()), ["prices.txt"]);
    assert_eq!(second["next"], Value::Null);

    // Only its own files are renamed, and they stay what they are.
    let rename = |id: &Value, patch: Value| json!({"do": "media_update", "id": id, "patch": patch});
    let named = done(
        ctx,
        "clerk",
        rename(&open["id"], json!({"name": "list.txt"})),
    )
    .await;
    assert_eq!(
        (&named["name"], &named["alt"]),
        (&json!("list.txt"), &json!("A list"))
    );
    for (who, id, patch, code) in [
        (
            "clerk",
            &open["id"],
            json!({"name": "list.html"}),
            "invalid",
        ),
        (
            "rival",
            &open["id"],
            json!({"name": "mine.txt"}),
            "capability_denied",
        ),
        ("rival", &shut["id"], json!({"alt": "x"}), "not_found"),
    ] {
        assert_eq!(refused(ctx, who, rename(id, patch)).await, code);
    }
    done(
        ctx,
        "rival",
        rename(&open["id"], json!({"alt": "Their prices"})),
    )
    .await;
    assert_eq!(done(ctx, "clerk", get(&open["id"])).await["alt"], "A list");
}

#[corlith_db::test]
async fn the_librarys_checks_and_each_packages_share_hold(db: Db) {
    let app = library(db, 1_000).await;
    let ctx = app.context();
    for (name, text) in [
        ("page.html", "<html><script>alert(1)</script></html>"),
        ("photo.png", "not a picture"),
        ("long.txt", &"x".repeat(2_000)),
    ] {
        let answer = tell(ctx, "clerk", save(name, text, false)).await;
        assert!(answer["error"].is_string(), "{name}: {answer}");
    }
    // Five at once, each of 300 bytes: three fit.
    let text = "y".repeat(300);
    let calls: Vec<_> = (0..5)
        .map(|n| save(&format!("n{n}.txt"), &text, true))
        .collect();
    let answers = together(calls.into_iter().map(|call| tell(ctx, "clerk", call))).await;
    let kept = answers.iter().filter(|a| a["ok"].is_object()).count();
    let full = answers.iter().filter(|a| a["error"] == "limit").count();
    assert_eq!((kept, full), (3, 2), "{answers:?}");
    done(ctx, "rival", save("r.txt", &text, true)).await;

    // Held while the package is here, and let go with it.
    let id = answers.iter().find_map(|a| a["ok"]["id"].as_str());
    let id = uuid::Uuid::parse_str(id.expect("one")).expect("id");
    let uses = || async { ctx.media.files().references(id).await.expect("reads").len() };
    assert_eq!(uses().await, 1);
    uninstall(
        ctx,
        &Actor::testing_operator(),
        None,
        &common_clerk::id("clerk"),
        None,
    )
    .await
    .expect("uninstalls");
    assert_eq!(uses().await, 0);
}

fn name(text: &str) -> Identifier {
    Identifier::new(text).expect("a name")
}

async fn item(ctx: &AppContext, subtype: &str, title: &str) -> String {
    ctx.entities
        .create(
            NewEntity::new(
                name("content"),
                name(subtype),
                EntityData::new(title).published(true),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("created")
        .id
        .to_string()
}

async fn subtype(ctx: &AppContext, subtype: &str) {
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name(subtype), "Report")
                .with_field(FieldDefinition::new(name("body"), "Body", name("text"))),
        )
        .await
        .expect("subtype");
}

fn set(id: &str, patch: Value) -> Value {
    json!({"do": "meta_set", "type": "content", "id": id, "patch": patch})
}

#[corlith_db::test]
async fn metadata_is_changed_whole_and_never_at_anothers_cost(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    hire(ctx, "clerk").await;
    subtype(ctx, "report").await;
    let (one, two) = (
        item(ctx, "report", "One").await,
        item(ctx, "report", "Two").await,
    );
    let get = |id: &str| json!({"do": "meta_get", "type": "content", "id": id});
    let whole = json!({"address": "/first", "title": "The first", "description": "Of two",
        "noindex": true, "redirects": ["/old", "/older"]});
    let changed = done(ctx, "clerk", set(&one, whole)).await;
    assert_eq!(changed["address"], "/first");
    assert_eq!(changed["noindex"], json!(true));
    assert_eq!(changed["redirects"], json!(["/old", "/older"]));
    assert_eq!(done(ctx, "clerk", get(&one)).await, changed);

    // Refused whole: the title is not changed either.
    for patch in [
        json!({"title": "Taken", "address": "/first"}),
        json!({"title": "Taken", "address": "/plugins/x"}),
        json!({"title": "Taken", "redirects": ["/old"]}),
        json!({"title": "Taken", "redirects": ["/new", "/first"]}),
    ] {
        let code = refused(ctx, "clerk", set(&two, patch.clone())).await;
        assert_eq!(code, "conflict", "{patch}");
    }
    let untouched = done(ctx, "clerk", get(&two)).await;
    assert_eq!(untouched["title"], Value::Null);
    assert_eq!(untouched["redirects"], json!([]));

    // What is left out stays; an empty title goes back to the site's; the list is whole.
    let less = json!({"title": "", "redirects": ["/older"]});
    let changed = done(ctx, "clerk", set(&one, less)).await;
    assert_eq!(changed["title"], Value::Null);
    assert_eq!(changed["description"], "Of two");
    assert_eq!(changed["redirects"], json!(["/older"]));
    // Freed, another item may have it.
    done(ctx, "clerk", set(&two, json!({"redirects": ["/old"]}))).await;
    // Moved, the item is still found where it was.
    let moved = done(ctx, "clerk", set(&one, json!({"address": "/primary"}))).await;
    assert_eq!(moved["redirects"], json!(["/first", "/older"]));

    assert_eq!(done(ctx, "clerk", get("no-such-id")).await, Value::Null);
    let nobody = uuid::Uuid::now_v7().to_string();
    assert_eq!(
        refused(ctx, "clerk", set(&nobody, json!({}))).await,
        "not_found"
    );
}

/// What a plugin set here would be public at once, without the review the item is under.
#[corlith_db::test]
async fn an_item_under_review_is_not_changed_past_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    hire(ctx, "clerk").await;
    subtype(ctx, "report").await;
    let id = item(ctx, "report", "Public").await;
    reviewed(ctx, "report").await;
    let patch = json!({"title": "Unreviewed"});
    assert_eq!(refused(ctx, "clerk", set(&id, patch)).await, "conflict");
}

/// Items of content type `subtype` are reviewed from now on.
async fn reviewed(ctx: &AppContext, subtype: &str) {
    let set_: StageSet = serde_json::from_value(json!({
        "name": "editorial", "label": "Review", "start": "draft",
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "published", "label": "Published", "live": true }
        ],
        "moves": [{ "name": "publish", "label": "Publish", "from": ["draft"], "to": "published" }],
        "subtypes": [subtype]
    }))
    .expect("set");
    stages::config::save(ctx, &Actor::testing_operator(), set_, true)
        .await
        .expect("stage set");
}

/// A package learns that a version waits and of which item, not what it says, and only if it may
/// read items of the type.
#[corlith_db::test]
async fn a_version_that_waits_is_told_by_its_items_id_only(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let listening = |name: &str, more: &str| {
        package(name, "1.0.0", |manifest| {
            let hook = "[[hooks]]\nname = \"entity.content.pending_saved\"\n\n[[routes]]";
            manifest
                .replacen("[[routes]]", hook, 1)
                .replace("\"visits:read\",", &format!("\"visits:read\", {more}"))
        })
    };
    let operator = Actor::testing_operator();
    let blind = listening("rival", "");
    let refusal = corlith_kernel::governance::plugins::install(ctx, &operator, &blind).await;
    let refusal = match refusal {
        Err(error) => error.to_string(),
        // Installed, it cannot be enabled.
        Ok(installed) => corlith_kernel::governance::plugins::enable(
            ctx,
            &operator,
            None,
            &id("rival"),
            installed.manifest.capabilities.iter().cloned().collect(),
            &installed.consent_sha256,
            &[],
        )
        .await
        .expect_err("may not listen")
        .to_string(),
    };
    assert!(refusal.contains("entity:read:content"), "{refusal}");

    install_and_enable(
        ctx,
        "clerk",
        &listening("clerk", "\"entity:read:content\","),
    )
    .await;
    subtype(ctx, "report").await;
    let item: uuid::Uuid = item(ctx, "report", "Public").await.parse().expect("an id");
    let told = || {
        done(
            ctx,
            "clerk",
            json!({"do": "get", "in": "told", "id": item.to_string()}),
        )
    };
    assert_eq!(told().await, Value::Null);
    let stored = ctx.entities.get_raw(item).await.expect("reads");
    let mut waiting = stored.data();
    waiting.title = "Secret plans".into();
    ctx.entities
        .save_pending(
            item,
            stored.latest_revision_id(),
            waiting,
            "draft".into(),
            RevisionMeta::default(),
        )
        .await
        .expect("saves");
    ctx.plugins.manager().settle().await;
    let found = told().await;
    let expected = json!({"entity_type": "content", "subtype": "report", "id": item});
    assert_eq!(found["value"]["event"], expected, "{found}");
}

/// A thousand items at once are far more than a plugin is told of at a time: what it has no place
/// for waits, and in the end it knows of every one. What does not fit, or may not be told any more,
/// is not told, and administrators hear of what was lost.
#[corlith_db::test]
async fn a_plugin_hears_of_every_item_of_a_bulk_change(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    install_and_enable(ctx, "clerk", &listening("clerk")).await;
    subtype(ctx, "report").await;
    let titles: Vec<String> = (0..1_000).map(|at| format!("Item {at}")).collect();
    let mut items = BTreeSet::new();
    for some in titles.chunks(20) {
        items.extend(together(some.iter().map(|title| item(ctx, "report", title))).await);
    }
    assert_eq!(items.len(), 1_000);
    ctx.plugins.manager().settle().await;
    let queue = JobFilter {
        job_type: Some("plugin.notification".into()),
        ..JobFilter::default()
    };
    assert!(
        ctx.jobs.matching(&queue).await.expect("counts") > 0,
        "nothing had to wait"
    );
    // Whatever is waiting is in the database: another server, or this one after a restart, has it.
    let runner = InlineRunner::new(ctx.jobs.jobs().clone());
    loop {
        let report = runner.run_queue("notifications").await.expect("runs");
        assert_eq!((report.dead, report.retried), (0, 0), "{report:?}");
        if report.attempts() > 0 {
            continue;
        }
        // What was refused as busy is due a little later.
        let pending = JobFilter {
            state: Some(corlith_jobs::JobState::Pending),
            ..queue.clone()
        };
        if ctx.jobs.matching(&pending).await.expect("counts") == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    let told = json!({"do": "aggregate", "in": "told", "aggregate": {"measures": {"count": {"op": "count"}}}});
    let told = done(ctx, "clerk", told).await;
    assert_eq!(told["groups"][0]["values"]["count"], json!(1_000), "{told}");
    for item in items.iter().step_by(97) {
        let one = done(ctx, "clerk", json!({"do": "get", "in": "told", "id": item})).await;
        assert_ne!(one, Value::Null, "{item}");
    }

    let clerk = id("clerk");
    let warnings = corlith_kernel::warnings::standing(ctx).await;
    assert!(
        !warnings.iter().any(|one| one.contains("clerk")),
        "{warnings:?}"
    );
    // Not subscribed to: kept or not, it is not told.
    let other = json!({"id": "other", "entity_type": "user", "title": "Somebody"});
    keep(ctx, &clerk, "entity.user.inserted", &other)
        .await
        .expect("kept");
    let report = runner.run_queue("notifications").await.expect("runs");
    assert_eq!((report.dead, report.succeeded), (1, 0), "{report:?}");
    let one = done(
        ctx,
        "clerk",
        json!({"do": "get", "in": "told", "id": "other"}),
    )
    .await;
    assert_eq!(one, Value::Null);
    // Too large to be kept.
    let large = json!({"id": "large", "title": "x".repeat(3_000_000)});
    let refused = keep(ctx, &clerk, "entity.content.inserted", &large).await;
    assert!(refused.is_err());
    let warnings = corlith_kernel::warnings::standing(ctx).await;
    assert!(
        warnings
            .iter()
            .any(|one| one.contains("`clerk` missed changes")),
        "{warnings:?}"
    );
}

fn listening(name: &str) -> Vec<u8> {
    package(name, "1.0.0", |manifest| {
        let hook = "[[hooks]]\nname = \"entity.content.inserted\"\n\n[[routes]]";
        manifest.replacen("[[routes]]", hook, 1).replace(
            "\"visits:read\",",
            "\"visits:read\", \"entity:read:content\",",
        )
    })
}

const INSERTED: &str = "entity.content.inserted";

fn inserted(at: usize, title: &str) -> Value {
    json!({"id": format!("item-{at}"), "entity_type": "content", "title": title})
}

/// When a plugin cannot take one, none of its others holds up those of the rest.
#[corlith_db::test]
async fn a_plugin_that_is_suspended_holds_up_no_other(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|settings| settings.plugins.fuel_per_call = 3_000_000)
    })
    .await;
    let ctx = app.context();
    for name in ["clerk", "rival"] {
        install_and_enable(ctx, name, &listening(name)).await;
    }
    // More than it can read with what a call may compute.
    let long = "x".repeat(200_000);
    for at in 0..20 {
        keep(ctx, &id("clerk"), INSERTED, &inserted(at, &long))
            .await
            .expect("kept");
    }
    keep(ctx, &id("rival"), INSERTED, &inserted(0, "Short"))
        .await
        .expect("kept");
    let runner = InlineRunner::new(ctx.jobs.jobs().clone());
    let report = runner.run_queue("packages").await.expect("runs");
    assert_eq!(report.attempts(), 0, "they have a queue of their own");
    let report = runner.run_queue("notifications").await.expect("runs");
    assert_eq!(report.succeeded, 1, "the rival's: {report:?}");
    assert!(report.dead > 0 && report.dead < 19, "{report:?}");
    assert_eq!(
        report.deferred, 1,
        "the others were not even tried: {report:?}"
    );
}

/// A server that had one while the plugin was removed keeps it; it does not reach the next plugin
/// of that name.
#[corlith_db::test]
async fn what_was_kept_does_not_reach_a_successor(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    install_and_enable(ctx, "clerk", &listening("clerk")).await;
    let clerk = id("clerk");
    keep(ctx, &clerk, INSERTED, &inserted(1, "Before"))
        .await
        .expect("kept");
    let runner = InlineRunner::new(ctx.jobs.jobs().clone());
    let claimed = runner.abandon_one("elsewhere", "notifications").await;
    claimed.expect("claims").expect("one");
    remove(ctx, "clerk").await;
    // A delivery that was under way when it went.
    keep(ctx, &clerk, INSERTED, &inserted(2, "Late"))
        .await
        .expect("dropped");
    install_and_enable(ctx, "clerk", &listening("clerk")).await;
    keep(ctx, &clerk, INSERTED, &inserted(3, "After"))
        .await
        .expect("kept");
    let past = corlith_db::Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::hours(1));
    ctx.db
        .execute(
            &Sql::update()
                .table("jobs")
                .value("lease_expires_at", past)
                .and_where(Expr::col("state").eq("running"))
                .to_owned(),
        )
        .await
        .expect("updated");
    assert_eq!(runner.recover().await.expect("recovers"), 1);
    ctx.db
        .execute(
            &Sql::update()
                .table("jobs")
                .value("run_at", past)
                .and_where(Expr::col("state").eq("pending"))
                .to_owned(),
        )
        .await
        .expect("updated");
    let report = runner.run_queue("notifications").await.expect("runs");
    assert_eq!((report.dead, report.succeeded), (1, 1), "{report:?}");
    let told = async |item: &str| {
        let one = json!({"do": "get", "in": "told", "id": item});
        done(ctx, "clerk", one).await
    };
    assert_eq!(told("item-1").await, Value::Null);
    assert_eq!(told("item-2").await, Value::Null);
    assert_ne!(told("item-3").await, Value::Null);
}

/// What a disabled plugin is not told in the end counts as lost.
#[corlith_db::test]
async fn a_disabled_plugins_loss_is_written_down(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|settings| settings.jobs.max_attempts = 1)
    })
    .await;
    let ctx = app.context();
    install_and_enable(ctx, "clerk", &listening("clerk")).await;
    keep(ctx, &id("clerk"), INSERTED, &inserted(1, "One"))
        .await
        .expect("kept");
    disable(ctx, &Actor::testing_operator(), None, &id("clerk"), None)
        .await
        .expect("disables");
    let runner = InlineRunner::new(ctx.jobs.jobs().clone());
    let report = runner.run_queue("notifications").await.expect("runs");
    assert_eq!(report.dead, 1, "{report:?}");
    let warnings = corlith_kernel::warnings::standing(ctx).await;
    let missed = |one: &String| one.contains("`clerk` missed changes");
    assert!(warnings.iter().any(missed), "{warnings:?}");
}
