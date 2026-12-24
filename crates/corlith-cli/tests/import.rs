//! **Importers** (ARCHITECTURE "Importers"): `corlith import run`, `status`, `messages` and
//! `rollback` over a small WordPress export file written by hand, on every backend
//! `TEST_DATABASE_URL` selects.
//!
//! What is proven here: a dry run says what a run does and changes nothing; entries, terms,
//! menus, dates, owners and old addresses come over, as parts where those hold a body whole and
//! as sanitised markup otherwise; running again makes nothing twice and brings only what is new
//! or different; a run that ended early goes on as the same run; what someone changed or deleted
//! here is left; a rollback deletes only what the run made and nobody changed; files are fetched
//! only when asked and only from the hosts named; nothing a file says reaches a terminal as a
//! control character; only the command line's operator imports.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use corlith_auth::NewUser;
use corlith_core::{Error, Identifier, Result};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_db::{Db, Timestamp};
use corlith_entity::{Entity, EntityQuery, FieldDefinition};
use corlith_kernel::governance::{self, Actor, AuditQuery, Bearer, Origin, Source};
use corlith_kernel::plugin_outside::Outbound;
use corlith_kernel::tools::{self, Flags, Front, Invoker, OperatorKey};
use corlith_kernel::{App, AppBuilder, AppContext};
use corlith_paths::menu::LinkTarget;
use corlith_plugin::{HostName, OutboundRequest, OutboundResponse};
use serde_json::{Value, json};

const SAMPLE: &str = include_str!("../../corlith-import/tests/fixtures/wordpress-export.xml");
const PIER: &str = "https://harbour.example/wp-content/uploads/2024/05/pier.png";

const DO: Flags = Flags {
    confirmed: true,
    dry_run: false,
};
const DRY: Flags = Flags {
    confirmed: false,
    dry_run: true,
};

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("an identifier")
}

fn operator() -> Invoker {
    Invoker::operator(&OperatorKey::testing())
}

/// The old site: what each address answers, and what was asked.
#[derive(Debug, Default)]
struct Web {
    answers: Mutex<BTreeMap<String, Vec<u8>>>,
    asked: Mutex<Vec<String>>,
    /// Done once, while it is asked.
    meanwhile: Mutex<Option<(Db, corlith_db::sea_query::UpdateStatement)>>,
}

impl Web {
    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.lock().expect("lock"))
    }
}

#[async_trait]
impl Outbound for Web {
    async fn resolve(&self, host: &HostName) -> Result<Vec<IpAddr>> {
        let inside = host.as_str().starts_with("inside.");
        let ip = if inside { "10.0.0.7" } else { "93.184.216.34" };
        Ok(vec![ip.parse().expect("an address")])
    }

    async fn fetch(&self, request: OutboundRequest) -> Result<OutboundResponse> {
        let body = self
            .answers
            .lock()
            .expect("lock")
            .get(&request.url)
            .cloned();
        self.asked.lock().expect("lock").push(request.url);
        let meanwhile = self.meanwhile.lock().expect("lock").take();
        if let Some((db, update)) = meanwhile {
            db.execute(&update).await?;
        }
        Ok(OutboundResponse {
            status: if body.is_some() { 200 } else { 404 },
            headers: Vec::new(),
            body: body.unwrap_or_default(),
        })
    }
}

fn png() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(4, 3)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .expect("a picture");
    bytes.into_inner()
}

struct Site {
    app: App,
    web: Arc<Web>,
    dir: tempfile::TempDir,
}

impl Site {
    fn ctx(&self) -> &AppContext {
        self.app.context()
    }

    fn file(&self, name: &str, text: &str) -> String {
        let path: PathBuf = self.dir.path().join(name);
        std::fs::write(&path, text).expect("a file");
        path.display().to_string()
    }

    async fn call(&self, tool: &str, input: Value, flags: Flags) -> Result<tools::Ran> {
        tools::run(self.ctx(), &operator(), tool, input, flags).await
    }

    /// Import `text`, with `more` input.
    async fn import(&self, text: &str, more: Value) -> Result<Value> {
        self.import_as(text, more, DO).await
    }

    async fn import_as(&self, text: &str, more: Value, flags: Flags) -> Result<Value> {
        let mut input = json!({ "export_file": self.file("export.xml", text) });
        for (name, value) in more.as_object().expect("an object") {
            input[name] = value.clone();
        }
        Ok(self.call("import.run", input, flags).await?.output)
    }

    async fn items(&self, subtype: &str) -> BTreeMap<String, Entity> {
        self.all("content", subtype).await
    }

    async fn all(&self, entity_type: &str, subtype: &str) -> BTreeMap<String, Entity> {
        self.ctx()
            .entities
            .query(
                &EntityQuery::new(name(entity_type))
                    .subtype(name(subtype))
                    .limit(100)
                    .with_context(json!({ "kind": "principal", "account": null, "roles": [], "admin": true, "permissions": [] })),
            )
            .await
            .expect("items")
            .items
            .into_iter()
            .map(|item| (item.title.clone(), item))
            .collect()
    }

    async fn count(&self, table: &'static str) -> i64 {
        self.ctx()
            .db
            .fetch_one::<(i64,)>(
                &Query::select()
                    .expr(Expr::col(corlith_db::sea_query::Asterisk).count())
                    .from(table)
                    .to_owned(),
            )
            .await
            .expect("counted")
            .0
    }

    /// How much there is of what an import writes.
    async fn all_counts(&self) -> Vec<i64> {
        let mut counts = Vec::new();
        for table in [
            "entities",
            "entity_revisions",
            "import_runs",
            "import_records",
            "import_messages",
            "authority_audit",
            "path_redirects",
        ] {
            counts.push(self.count(table).await);
        }
        counts
    }

    async fn messages(&self) -> Vec<Value> {
        let ran = self
            .call("import.messages", json!({ "limit": 1000 }), DO)
            .await
            .expect("messages");
        ran.output["messages"].as_array().expect("rows").clone()
    }

    /// Every run stands as `state`, and gave its last sign of life `seconds` ago.
    async fn runs_stand(&self, state: &str, seconds: i64) {
        let at = chrono::Utc::now() - chrono::TimeDelta::seconds(seconds);
        let set = Query::update()
            .table("import_runs")
            .value("state", state)
            .value("updated_at", Timestamp::saturating(at))
            .to_owned();
        self.ctx().db.execute(&set).await.expect("set");
    }

    async fn state(&self, run: &Value) -> String {
        let ran = self
            .call("import.status", json!({ "run": run }), DO)
            .await
            .expect("status");
        ran.output["runs"][0]["state"]
            .as_str()
            .expect("a state")
            .to_owned()
    }

    /// Roll run `run` back while the time a file is kept after its last use passes at once.
    async fn roll_back(&self, run: &Value) -> Value {
        let released = Query::update()
            .table("files")
            .value(
                "updated_at",
                Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::seconds(180)),
            )
            .to_owned();
        let time = async {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                // Not before what showed the files is gone: that is when it begins.
                if self.items("article").await.is_empty() && self.items("page").await.is_empty() {
                    self.ctx().db.execute(&released).await.expect("aged");
                }
            }
        };
        tokio::select! {
            done = self.call("import.rollback", json!({ "run": run }), DO) => {
                done.expect("rolled back").output
            }
            () = time => unreachable!("it never ends"),
        }
    }

    fn answer(&self, address: &str, bytes: Vec<u8>) {
        let mut answers = self.web.answers.lock().expect("lock");
        answers.insert(address.to_owned(), bytes);
    }

    async fn account(&self, username: &str) -> uuid::Uuid {
        let email = format!("{username}@example.com");
        let new = NewUser::new(username, &email, "correct horse battery staple");
        let made = self
            .ctx()
            .users
            .create(&corlith_auth::testing::authorized(), new)
            .await;
        made.expect("an account").id
    }

    async fn update(&self, item: &Entity, title: &str) {
        self.call(
            "content.update",
            json!({ "type": item.subtype, "id": item.id, "title": title }),
            DO,
        )
        .await
        .expect("changed");
    }
}

fn field(field_name: &str, field_type: &str, settings: Value) -> FieldDefinition {
    FieldDefinition::new(name(field_name), field_name, name(field_type)).settings(settings)
}

fn terms_field(field_name: &str, set: &str) -> FieldDefinition {
    let mut found = field(
        field_name,
        "entity_reference",
        json!({ "target_type": "term", "target_subtypes": [set], "on_delete": "set_null" }),
    );
    found.cardinality = corlith_entity::Cardinality::Unlimited;
    found
}

/// A site ready for the sample: articles with parts, markup, an excerpt, a picture and terms;
/// pages with markup and a page they are below.
async fn site(db: Db) -> Site {
    let web = Arc::new(Web::default());
    let app = AppBuilder::testing(db)
        .outbound(Arc::clone(&web) as Arc<dyn Outbound>)
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    let by = Actor::testing_operator();
    for set in ["categories", "tags"] {
        corlith_kernel::terms::create_set(ctx, &by, name(set), set, "")
            .await
            .expect("a term set");
    }
    let mut article = ctx
        .subtypes
        .get(&name("content"), &name("article"))
        .await
        .expect("article");
    article.fields.extend([
        field("parts", "composition", json!({ "format": "rich" })),
        field("text", "formatted_text", json!({})),
        field("summary", "long_text", json!({})),
        field("picture", "image", json!({})),
        terms_field("categories", "categories"),
        terms_field("tags", "tags"),
    ]);
    ctx.entity_access
        .update_subtype(&by, article)
        .await
        .expect("fields");
    let mut page = ctx
        .subtypes
        .get(&name("content"), &name("page"))
        .await
        .expect("page");
    page.fields.extend([
        field("text", "formatted_text", json!({})),
        field(
            "parent",
            "entity_reference",
            json!({ "target_type": "content", "target_subtypes": ["page"], "on_delete": "set_null" }),
        ),
    ]);
    ctx.entity_access
        .update_subtype(&by, page)
        .await
        .expect("fields");
    Site {
        app,
        web,
        dir: tempfile::tempdir().expect("a directory"),
    }
}

/// An export of one site, with these items.
fn export(items: &str) -> String {
    format!(
        r#"<?xml version="1.0"?><rss version="2.0" xmlns:excerpt="http://wordpress.org/export/1.2/excerpt/" xmlns:content="http://purl.org/rss/1.0/modules/content/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:wp="http://wordpress.org/export/1.2/"><channel><title>Old</title><link>https://old.example</link><wp:wxr_version>1.2</wp:wxr_version><wp:base_site_url>https://old.example</wp:base_site_url><wp:base_blog_url>https://old.example</wp:base_blog_url>{items}</channel></rss>"#
    )
}

fn page(id: u32, title: &str, parent: u32, body: &str) -> String {
    format!(
        "<item><title><![CDATA[{title}]]></title><link>https://old.example/p{id}/</link><content:encoded><![CDATA[{body}]]></content:encoded><wp:post_id>{id}</wp:post_id><wp:post_date_gmt>2020-01-01 00:00:00</wp:post_date_gmt><wp:status>publish</wp:status><wp:post_parent>{parent}</wp:post_parent><wp:post_type>page</wp:post_type></item>"
    )
}

#[corlith_db::test]
async fn a_dry_run_says_what_comes_and_changes_nothing(db: Db) {
    let site = site(db).await;
    let before = site.all_counts().await;
    let would = site.import_as(SAMPLE, json!({}), DRY).await.expect("dry");
    assert_eq!(site.all_counts().await, before);
    assert_eq!(would["dry_run"], true);
    assert_eq!(would["run"], Value::Null);
    let counts = &would["counts"];
    assert_eq!(counts["entries of type post"]["new"], 3, "{would:#}");
    assert_eq!(counts["entries of type page"]["new"], 2);
    assert_eq!(counts["terms of category"]["new"], 2);
    assert_eq!(counts["terms of post_tag"]["new"], 1);
    assert_eq!(counts["menu links"]["new"], 3);
    assert_eq!(counts["old addresses"]["new"], 4);
    assert_eq!(counts["files"]["not_imported"], 1);
    let text = would.to_string();
    for said in [
        "1 comments",
        "revision",
        "acme/opening-hours",
        "[gallery]",
        "--fetch-media",
    ] {
        assert!(text.contains(said), "{said}: {would:#}");
    }
    // The run does what it said.
    let did = site.import(SAMPLE, json!({})).await.expect("run");
    assert_eq!(did["state"], "completed");
    for what in [
        "entries of type post",
        "entries of type page",
        "terms of category",
        "menu links",
        "old addresses",
    ] {
        assert_eq!(did["counts"][what], counts[what], "{what}");
    }
    // An address something here has, and one that two entries had, are told before.
    let clash = export(
        &(page(5, "One", 0, "<p>x</p>").replace("/p5/", "/about/")
            + &page(6, "Two", 0, "<p>x</p>")
            + &page(7, "Three", 0, "<p>x</p>").replace("/p7/", "/p6/")),
    );
    let would = site.import_as(&clash, json!({}), DRY).await.expect("dry");
    assert_eq!(would["clashed"], 2, "{would:#}");
}

#[corlith_db::test]
async fn a_site_comes_over(db: Db) {
    let site = site(db).await;
    let ctx = site.ctx();
    let ann = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new(
                "ann_here",
                "ann@example.com",
                "correct horse battery staple",
            ),
        )
        .await
        .expect("an account");
    let users = site.count("users").await;
    let map = site.file("map.yaml", "authors:\n  ann: ann_here\n");
    let did = site
        .import(SAMPLE, json!({ "map": map }))
        .await
        .expect("run");
    let articles = site.items("article").await;
    assert_eq!(articles.len(), 3, "{did:#}");
    let tides = &articles["Tide tables & how to read them"];
    assert!(tides.status);
    assert_eq!(tides.owner_id, Some(ann.id));
    assert_eq!(tides.created_at.to_rfc3339(), "2024-05-02T09:00:00+00:00");
    assert_eq!(tides.fields["summary"], "How to read a tide table.");
    let parts = tides.fields["parts"].to_string();
    for held in ["paragraph", "heading", "list", "table", "code", "/about"] {
        assert!(parts.contains(held), "{held}: {parts}");
    }
    assert!(tides.fields.get("text").is_none_or(Value::is_null));
    assert!(tides.fields.get("picture").is_none_or(Value::is_null));
    let categories = site.all("term", "categories").await;
    let sub = &categories["Tides & currents"];
    assert_eq!(sub.fields["parent"], json!(categories["Sea"].id));
    assert_eq!(tides.fields["categories"], json!([sub.id]));
    assert_eq!(
        tides.fields["tags"],
        json!([site.all("term", "tags").await["Boats"].id])
    );
    // What parts do not hold is markup; a short code stays as text.
    let old = &articles["An old post"];
    assert_eq!(old.owner_id, None);
    let text = old
        .fields
        .get("text")
        .map(Value::to_string)
        .unwrap_or_default();
    let parts = old
        .fields
        .get("parts")
        .map(Value::to_string)
        .unwrap_or_default();
    assert!((text + &parts).contains("[gallery"), "{old:?}");
    assert!(!articles["Not finished"].status);
    let pages = site.items("page").await;
    assert_eq!(pages["Crew"].fields["parent"], json!(pages["About"].id));
    // The log of a revision says where it came from.
    let revisions = ctx.entities.revisions(tides.id).await.expect("read");
    let revision = revisions.first().expect("a revision");
    assert!(
        revision.log.contains("Imported: entry 11 of"),
        "{}",
        revision.log
    );
    // The old addresses lead to the items; the menu is made as it was.
    let redirect = ctx
        .paths
        .redirect_at("/2024/05/tide-tables")
        .await
        .expect("read")
        .expect("a redirect");
    assert!(format!("{:?}", redirect.target).contains(&tides.id.to_string()));
    let menu = ctx.paths.menu("main_menu").await.expect("a menu");
    assert_eq!(menu.links.len(), 2, "{menu:?}");
    assert_eq!(
        menu.links[0].target,
        LinkTarget::Item {
            id: pages["About"].id
        }
    );
    assert_eq!(
        menu.links[0].children[0].target,
        LinkTarget::Term { id: sub.id }
    );
    assert_eq!(site.count("users").await, users);
    // Both phases are recorded, and nothing was asked of another server.
    let log = governance::audit_log(
        ctx,
        &AuditQuery {
            action: Some("import.run".to_owned()),
            limit: 10,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("read");
    assert_eq!(log.entries.len(), 2);
    assert!(site.web.asked().is_empty());
    let status = site
        .call("import.status", json!({}), DO)
        .await
        .expect("status");
    assert_eq!(status.output["runs"][0]["state"], "completed");
}

#[corlith_db::test]
async fn running_again_makes_nothing_twice_and_leaves_what_people_changed(db: Db) {
    let site = site(db).await;
    site.import(SAMPLE, json!({})).await.expect("run");
    let (entities, revisions) = (
        site.count("entities").await,
        site.count("entity_revisions").await,
    );
    let again = site.import(SAMPLE, json!({})).await.expect("again");
    assert_eq!(again["counts"]["entries of type post"]["unchanged"], 3);
    assert_eq!(again["counts"]["menu links"]["unchanged"], 3);
    assert_eq!(site.count("entities").await, entities);
    assert_eq!(site.count("entity_revisions").await, revisions);

    // One changed here and in the file, one only in the file, one deleted here.
    let articles = site.items("article").await;
    site.update(&articles["An old post"], "Ours now").await;
    let doomed = &articles["Not finished"];
    site.call(
        "content.delete",
        json!({ "type": "article", "id": doomed.id }),
        DO,
    )
    .await
    .expect("deleted");
    let later = SAMPLE
        .replace("An old post", "Their new title")
        .replace("How to read a tide table.", "Read it well.");
    let did = site.import(&later, json!({})).await.expect("later");
    let count = &did["counts"]["entries of type post"];
    assert_eq!((&count["updated"], &count["kept"]), (&json!(1), &json!(2)));
    let articles = site.items("article").await;
    assert_eq!(articles.len(), 2);
    assert!(articles.contains_key("Ours now"));
    assert_eq!(
        articles["Tide tables & how to read them"].fields["summary"],
        "Read it well."
    );
    let notes = site.messages().await;
    assert_eq!(notes.iter().filter(|m| m["level"] == "note").count(), 2);
}

#[corlith_db::test]
async fn a_run_that_ended_early_goes_on(db: Db) {
    let site = site(db).await;
    let first = site
        .import(SAMPLE, json!({ "limit": 2 }))
        .await
        .expect("limited");
    assert_eq!(first["state"], "limited");
    let made = site.items("article").await.len() + site.items("page").await.len();
    assert_eq!(made, 2);
    // A run that was killed stands as `running` and gives no sign of life; it goes on under the
    // same id.
    site.runs_stand("running", 31).await;
    let rest = site.import(SAMPLE, json!({})).await.expect("the rest");
    assert_eq!(rest["run"], first["run"]);
    assert_eq!(rest["state"], "completed");
    assert_eq!(site.items("article").await.len(), 3);
    assert_eq!(site.items("page").await.len(), 2);
    assert_eq!(site.count("import_runs").await, 1);
}

#[corlith_db::test]
async fn a_rollback_deletes_only_what_nobody_changed(db: Db) {
    let site = site(db).await;
    // A term that was here is used, and stays.
    site.call(
        "term.create",
        json!({ "type": "tags", "title": "boats" }),
        DO,
    )
    .await
    .expect("a term");
    let before = site.count("entities").await;
    let run = site.import(SAMPLE, json!({})).await.expect("run");
    let old = site.items("article").await["An old post"].clone();
    site.update(&old, "Ours now").await;
    let all = site.all_counts().await;
    let would = site
        .call("import.rollback", json!({ "run": run["run"] }), DRY)
        .await
        .expect("dry")
        .output;
    assert_eq!(site.all_counts().await, all);
    let did = site
        .call("import.rollback", json!({ "run": run["run"] }), DO)
        .await
        .expect("rolled back")
        .output;
    assert_eq!(did["deleted"]["entry"], 4, "{did:#}");
    assert_eq!(would["deleted"]["entry"], 4, "{would:#}");
    assert_eq!(did["deleted"]["menu_link"], 3);
    // The changed article stays, and the term it has.
    let kept: Vec<&Value> = did["kept"].as_array().expect("a list").iter().collect();
    assert!(
        kept.iter().any(|left| left["here"] == json!(old.id)),
        "{did:#}"
    );
    assert!(kept.iter().any(|left| left["kind"] == "term"), "{did:#}");
    assert_eq!(site.items("article").await.len(), 1);
    assert!(site.items("page").await.is_empty());
    assert!(site.all("term", "tags").await.contains_key("boats"));
    assert_eq!(site.count("entities").await, before + 2);
    // What went can be imported again; what stayed is not doubled.
    site.import(SAMPLE, json!({})).await.expect("again");
    assert_eq!(site.items("article").await.len(), 3);
    assert!(site.items("article").await.contains_key("Ours now"));
}

#[corlith_db::test]
async fn files_come_only_when_asked_and_only_from_the_hosts_named(db: Db) {
    let site = site(db).await;
    site.web
        .answers
        .lock()
        .expect("lock")
        .insert(PIER.to_owned(), png());
    for bad in [
        json!({ "fetch_media": true }),
        json!({ "media_hosts": ["harbour.example"] }),
        json!({ "fetch_media": true, "media_hosts": ["harbour.example/x"] }),
    ] {
        site.import(SAMPLE, bad).await.expect_err("refused");
    }
    let other = json!({ "fetch_media": true, "media_hosts": ["other.example"] });
    site.import(SAMPLE, other).await.expect("run");
    assert!(site.web.asked().is_empty());
    let named = json!({ "fetch_media": true, "media_hosts": ["harbour.example"] });
    let dry = site
        .import_as(SAMPLE, named.clone(), DRY)
        .await
        .expect("dry");
    assert_eq!(dry["counts"]["files"]["new"], 1);
    assert!(site.web.asked().is_empty());
    let did = site.import(SAMPLE, named.clone()).await.expect("run");
    assert_eq!(site.web.asked(), [PIER]);
    assert_eq!(did["counts"]["files"]["new"], 1, "{did:#}");
    let tides = &site.items("article").await["Tide tables & how to read them"];
    let file = tides.fields["picture"]["file_id"].as_str().expect("a file");
    assert_eq!(tides.fields["picture"]["alt"], "The pier at low water");
    assert!(tides.fields["parts"].to_string().contains(file));
    // It is here now: not asked for again.
    site.import(SAMPLE, named).await.expect("again");
    assert!(site.web.asked().is_empty());

    // A name that leads inside, what is no picture, and what is not there: said, and no more.
    let item = |id: u32, address: &str| {
        format!(
            "<item><title>f</title><wp:post_id>{id}</wp:post_id><wp:status>inherit</wp:status><wp:post_type>attachment</wp:post_type><wp:attachment_url>{address}</wp:attachment_url></item>"
        )
    };
    let script = "https://old.example/u/script.png";
    site.web
        .answers
        .lock()
        .expect("lock")
        .insert(script.to_owned(), b"<script>alert(1)</script>".to_vec());
    let bad = [
        "https://inside.example/a.png",
        script,
        "https://old.example/u/none.png",
    ];
    let shown: String = bad
        .iter()
        .map(|address| format!("<img src=\"{address}\" alt=\"x\">"))
        .collect();
    let files: String = (1_u32..)
        .zip(bad)
        .map(|(id, address)| item(id, address))
        .collect();
    let text = export(&(files + &page(9, "Shows", 0, &shown)));
    let did = site
        .import(
            &text,
            json!({ "fetch_media": true, "media_hosts": ["inside.example", "old.example"] }),
        )
        .await
        .expect("run");
    assert_eq!(did["counts"]["files"]["not_imported"], 3, "{did:#}");
    assert!(!site.web.asked().iter().any(|url| url.contains("inside")));
    assert!(site.items("page").await.contains_key("Shows"));
}

#[corlith_db::test]
async fn a_file_is_data(db: Db) {
    let site = site(db).await;
    // An entity, and a file cut short: nothing is written.
    let before = site.all_counts().await;
    let entity = SAMPLE.replacen(
        "<rss ",
        "<!DOCTYPE rss [<!ENTITY x SYSTEM \"file:///etc/passwd\">]><rss ",
        1,
    );
    let cut = &SAMPLE[..SAMPLE.len() / 2];
    for text in [entity.as_str(), cut, "", "<rss/>"] {
        site.import(text, json!({})).await.expect_err("refused");
    }
    let nobody = site.file("map.yaml", "authors: { ann: nobody }\n");
    site.import(SAMPLE, json!({ "map": nobody }))
        .await
        .expect_err("no such account");
    assert_eq!(site.all_counts().await, before);

    // Markup is sanitised; a control character reaches neither the site nor a terminal.
    let body = "<p onclick=\"x()\">Hi <sup>there</sup></p><script>alert(1)</script><a href=\"javascript:alert(1)\">go</a>";
    let items = page(1, "Bad &#27;[31m\u{202e}title", 2, body)
        + &page(2, "Loop", 1, "<p>x</p>")
        + &page(2, "Twice", 0, "<p>x</p>");
    let did = site.import(&export(&items), json!({})).await.expect("run");
    let pages = site.items("page").await;
    assert_eq!(pages.len(), 2, "{did:#}");
    let bad = pages
        .values()
        .find(|page| page.title.starts_with("Bad"))
        .expect("the page");
    let text = bad.fields["text"]["value"].as_str().expect("markup");
    assert!(
        text.contains("there")
            && text.contains("go")
            && !text.contains("script")
            && !text.contains("onclick"),
        "{text}"
    );
    for tool in ["import.status", "import.messages"] {
        let ran = site.call(tool, json!({}), DO).await.expect("reads");
        assert!(!ran.text.is_empty());
        for line in ran.text {
            assert!(
                !line.contains(|c: char| c.is_control() || c == '\u{202e}'),
                "{line:?}"
            );
        }
    }
}

#[corlith_db::test]
async fn only_the_operator_imports(db: Db) {
    let site = site(db).await;
    let root = site
        .ctx()
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new("root", "root@example.com", "correct horse battery staple"),
        )
        .await
        .expect("an account");
    site.ctx()
        .users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            root.id,
            ["administrator"],
        )
        .await
        .expect("administrator");
    let principal = site
        .ctx()
        .access
        .principal_for(Some(root.id))
        .await
        .expect("principal");
    let actor = Actor::for_request(
        &principal,
        Origin::testing(Bearer::Session, true).with_session("0123456789abcdef".to_owned()),
        Source::Api,
    );
    let run = site.import(&export(""), json!({})).await.expect("a run")["run"].clone();
    let file = site.file("export.xml", SAMPLE);
    let before = site.all_counts().await;
    for front in [Front::Cli, Front::Api, Front::Agent] {
        let who = Invoker::of(principal.clone(), actor.clone(), front);
        for (tool, input) in [
            ("import.run", json!({ "export_file": file })),
            ("import.rollback", json!({ "run": run })),
        ] {
            let refused = tools::run(site.ctx(), &who, tool, input, DO)
                .await
                .expect_err("refused");
            // The tool is not there at all on the other fronts.
            let expected = match front {
                Front::Cli => matches!(refused, Error::AccessDenied(_)),
                _ => matches!(refused, Error::NotFound(_)),
            };
            assert!(expected, "{front:?} {tool}: {refused}");
        }
    }
    assert_eq!(site.all_counts().await, before);
}

const FETCH: &str = "harbour.example";

fn fetching(host: &str) -> Value {
    json!({ "fetch_media": true, "media_hosts": [host] })
}

/// Seventy-first review BL11: of the runs and rollbacks over one site, one works. One that was
/// killed gives no sign of life, and makes room.
#[corlith_db::test]
async fn one_run_works_at_a_time(db: Db) {
    let site = site(db).await;
    let first = site
        .import(SAMPLE, json!({ "limit": 1 }))
        .await
        .expect("limited");
    let run = json!({ "run": first["run"] });
    for state in ["running", "rolling_back"] {
        site.runs_stand(state, 20).await;
        let before = site.all_counts().await;
        // The same file, and another of the same site.
        let later = SAMPLE.replace("An old post", "A newer post");
        for text in [SAMPLE, &later] {
            let refused = site.import(text, json!({})).await.expect_err("refused");
            assert!(matches!(refused, Error::Conflict(_)), "{refused}");
            assert!(refused.to_string().contains("at work"), "{refused}");
        }
        for (input, flags) in [(&run, DO), (&run, DRY), (&json!({}), DO)] {
            let refused = site
                .call("import.rollback", input.clone(), flags)
                .await
                .expect_err("refused");
            assert!(matches!(refused, Error::Conflict(_)), "{refused}");
        }
        assert_eq!(site.all_counts().await, before);
        assert_eq!(site.state(&first["run"]).await, state);
        // A run over what came from another site is none of its business.
        let host = format!("{}.example", state.replace('_', "-"));
        let other = export(&page(1, state, 0, "<p>x</p>")).replace("old.example", &host);
        site.import(&other, json!({})).await.expect("another site");
        site.runs_stand("completed", 0).await;
    }
    // A rollback that was killed can be done again.
    site.runs_stand("rolling_back", 31).await;
    let done = site.call("import.rollback", run, DO).await.expect("again");
    assert_eq!(done.output["kept_count"], 0);
    assert_eq!(site.state(&first["run"]).await, "rolled_back");

    // Two that begin together: what each holds is asked under one lock.
    let (one, other) = tokio::join!(
        site.import(SAMPLE, json!({})),
        site.call(
            "import.run",
            json!({ "export_file": site.file("same.xml", SAMPLE) }),
            DO
        ),
    );
    assert!(one.is_ok() || other.is_ok());
    for error in [one.err(), other.err()].into_iter().flatten() {
        assert!(matches!(error, Error::Conflict(_)), "{error}");
    }
    assert_eq!(site.items("article").await.len(), 3);
}

/// BL11: a run that lost its place, because it gave no sign of life for too long, ends and leaves
/// the row to whoever has it.
#[corlith_db::test]
async fn a_run_that_lost_its_place_ends(db: Db) {
    let site = site(db).await;
    let taken = Query::update()
        .table("import_runs")
        .value("counts", json!({ "of": "another" }))
        .value(
            "updated_at",
            Timestamp::saturating(chrono::Utc::now() + chrono::TimeDelta::seconds(9)),
        )
        .to_owned();
    *site.web.meanwhile.lock().expect("lock") = Some((site.ctx().db.clone(), taken));
    site.answer(PIER, png());
    let error = site
        .import(SAMPLE, fetching(FETCH))
        .await
        .expect_err("it lost its place");
    assert!(error.to_string().contains("sign of life"), "{error}");
    let status = site
        .call("import.status", json!({}), DO)
        .await
        .expect("status")
        .output;
    assert_eq!(status["runs"][0]["counts"], json!({ "of": "another" }));
    assert_eq!(status["runs"][0]["state"], "running");
}

/// BL14, and what BL17 names: files, redirects and menus go too, and the run ends rolled back
/// whole, although the files were in use a moment before.
#[corlith_db::test]
async fn a_rollback_takes_files_redirects_and_menus_along(db: Db) {
    let site = site(db).await;
    site.answer(PIER, png());
    let before = site.count("entities").await;
    let run = site.import(SAMPLE, fetching(FETCH)).await.expect("run");
    assert_eq!(site.count("files").await, 1);
    assert_eq!(site.count("path_redirects").await, 4);
    assert!(site.ctx().paths.menu("main_menu").await.is_ok());
    let did = site.roll_back(&run["run"]).await;
    assert_eq!(did["kept_count"], 0, "{did:#}");
    for (kind, count) in [
        ("file", 1),
        ("address", 4),
        ("menu", 1),
        ("menu_link", 3),
        ("entry", 5),
    ] {
        assert_eq!(did["deleted"][kind], count, "{kind}: {did:#}");
    }
    assert_eq!(site.state(&run["run"]).await, "rolled_back");
    for table in ["files", "path_redirects", "import_records"] {
        assert_eq!(site.count(table).await, 0, "{table}");
    }
    assert_eq!(site.count("entities").await, before);
    assert!(site.ctx().paths.menu("main_menu").await.is_err());
    // There is none left to roll back, and everything can come again.
    let none = site.call("import.rollback", json!({}), DO).await;
    assert!(matches!(none, Err(Error::NotFound(_))));
    let again = site.import(SAMPLE, fetching(FETCH)).await.expect("again");
    assert_eq!(again["counts"]["files"]["new"], 1);

    // A link somebody put below one of the import's keeps that one, and the menu.
    let menu = site.ctx().paths.menu("main_menu").await.expect("a menu");
    site.call(
        "menu.add",
        json!({ "menu": "main_menu", "id": "ours", "title": "Ours", "path": "/ours", "parent": menu.links[1].id }),
        DO,
    )
    .await
    .expect("added");
    let did = site.roll_back(&again["run"]).await;
    let kept: Vec<&str> = did["kept"]
        .as_array()
        .expect("a list")
        .iter()
        .filter_map(|left| left["kind"].as_str())
        .collect();
    assert_eq!(kept, ["menu_link", "menu"], "{did:#}");
    let menu = site.ctx().paths.menu("main_menu").await.expect("a menu");
    assert_eq!(menu.links.len(), 1, "{menu:?}");
    assert_eq!(menu.links[0].children[0].id, "ours");
    assert_eq!(site.state(&again["run"]).await, "partly_rolled_back");
}

/// BL12: a file its owner had is used, and is not the import's to delete. BL13: one that somebody
/// deleted here does not come again.
#[corlith_db::test]
async fn a_persons_own_file_and_a_deleted_one_are_left(db: Db) {
    let site = site(db).await;
    site.account("ann_here").await;
    let map = site.file("map.yaml", "default_author: ann_here\n");
    let picture = |host: &str| {
        let address = format!("https://{host}/u/a.png");
        site.answer(&address, png());
        let file = format!(
            "<item><title>f</title><wp:post_id>1</wp:post_id><wp:status>inherit</wp:status><wp:post_type>attachment</wp:post_type><wp:attachment_url>{address}</wp:attachment_url></item>"
        );
        let shows = page(
            2,
            host,
            0,
            &format!("<p>x<img src=\"{address}\" alt=\"x\"></p>"),
        );
        export(&(file + &shows)).replace("https://old.example", &format!("https://{host}"))
    };
    let with = |host: &str| json!({ "map": map, "fetch_media": true, "media_hosts": [host] });
    // What the first brought is, for the second, a file its owner has.
    let first = picture("one.example");
    let did = site.import(&first, with("one.example")).await.expect("run");
    assert_eq!(did["counts"]["files"]["new"], 1, "{did:#}");
    let second = picture("two.example");
    let did = site
        .import(&second, with("two.example"))
        .await
        .expect("run");
    let count = &did["counts"]["files"];
    assert_eq!((&count["new"], &count["used"]), (&json!(0), &json!(1)));
    assert_eq!(count["not_imported"], 0, "{did:#}");
    assert_eq!(site.count("files").await, 1);
    let undone = site
        .call("import.rollback", json!({ "run": did["run"] }), DO)
        .await
        .expect("rolled back")
        .output;
    assert_eq!(undone["kept_count"], 0, "{undone:#}");
    // Its address was taken: that of the first site's page.
    assert_eq!(undone["deleted"], json!({ "entry": 1 }));
    assert_eq!(site.count("files").await, 1);

    site.web.asked();
    for table in ["file_references", "files"] {
        let delete = Query::delete().from_table(table).to_owned();
        site.ctx().db.execute(&delete).await.expect("deleted");
    }
    let dry = site
        .import_as(&first, with("one.example"), DRY)
        .await
        .expect("dry");
    let did = site.import(&first, with("one.example")).await.expect("run");
    for said in [&dry, &did] {
        let count = &said["counts"]["files"];
        assert_eq!((&count["new"], &count["kept"]), (&json!(0), &json!(1)));
        assert_eq!(count["not_imported"], 0, "{said:#}");
    }
    assert!(site.web.asked().is_empty());
    assert_eq!(site.count("files").await, 0);
    let notes = site.messages().await;
    assert!(
        notes
            .iter()
            .any(|note| note["kind"] == "file" && note["level"] == "note"),
        "{notes:#?}"
    );
}

/// What BL17 names: what is published here, and what is not.
#[corlith_db::test]
async fn only_what_was_public_is_published(db: Db) {
    let site = site(db).await;
    let draft = |id: u32, title: &str| {
        page(id, title, 0, "<p>x</p>").replace(
            "<wp:status>publish</wp:status>",
            "<wp:status>draft</wp:status>",
        )
    };
    let protected = page(1, "Protected", 0, "<p>x</p>").replace(
        "<wp:status>",
        "<wp:post_password>hunter2</wp:post_password><wp:status>",
    );
    let text = export(&(protected.clone() + &draft(2, "Draft") + &draft(3, "Edited here")));
    site.import(&text, json!({})).await.expect("run");
    let pages = site.items("page").await;
    assert_eq!(pages.len(), 3);
    assert!(pages.values().all(|page| !page.status));
    assert_eq!(site.count("path_redirects").await, 0);
    assert!(!format!("{pages:?}").contains("hunter2"));

    // Published there since: published here, unless somebody changed it here.
    site.update(&pages["Edited here"], "Ours").await;
    let text = export(
        &(protected + &page(2, "Draft", 0, "<p>x</p>") + &page(3, "Edited here", 0, "<p>x</p>")),
    );
    let did = site.import(&text, json!({})).await.expect("run");
    let count = &did["counts"]["entries of type page"];
    assert_eq!((&count["updated"], &count["kept"]), (&json!(1), &json!(1)));
    let pages = site.items("page").await;
    assert!(pages["Draft"].status);
    assert!(!pages["Protected"].status && !pages["Ours"].status);
    assert!(
        site.ctx()
            .paths
            .redirect_at("/p2")
            .await
            .expect("read")
            .is_some()
    );
    assert!(
        site.ctx()
            .paths
            .redirect_at("/p1")
            .await
            .expect("read")
            .is_none()
    );

    // A type that goes through review: nothing of it is published by an import.
    let set: corlith_kernel::stages::StageSet = serde_json::from_value(json!({
        "name": "editorial", "label": "Editorial",
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "published", "label": "Published", "live": true }
        ],
        "start": "draft",
        "moves": [
            { "name": "publish", "label": "Publish", "from": ["draft"], "to": "published" },
            { "name": "back", "label": "Back", "from": ["published"], "to": "draft" }
        ],
        "subtypes": ["article"]
    }))
    .expect("a stage set");
    corlith_kernel::stages::config::save(site.ctx(), &Actor::testing_operator(), set, true)
        .await
        .expect("saved");
    let post = page(9, "Staged", 0, "<p>x</p>").replace(
        "<wp:post_type>page</wp:post_type>",
        "<wp:post_type>post</wp:post_type>",
    );
    let did = site.import(&export(&post), json!({})).await.expect("run");
    assert!(did["without"].to_string().contains("review"), "{did:#}");
    assert!(!site.items("article").await["Staged"].status);
    assert!(
        site.ctx()
            .paths
            .redirect_at("/p9")
            .await
            .expect("read")
            .is_none()
    );
}

/// Dates no calendar here begins with: every database keeps what it is given, or the date of the
/// import stands.
#[corlith_db::test]
async fn a_date_long_ago_is_one_every_database_holds(db: Db) {
    let site = site(db).await;
    let dated = |id: u32, title: &str, at: &str| {
        page(id, title, 0, "<p>x</p>").replace("2020-01-01 00:00:00", at)
    };
    let items = dated(1, "Old", "1000-01-01 00:00:00")
        + &dated(2, "First", "0001-01-01 00:00:00")
        + &dated(3, "Before", "-0044-03-15 12:00:00")
        + &dated(4, "Ahead", "9999-12-31 23:59:59");
    site.import(&export(&items), json!({})).await.expect("run");
    let pages = site.items("page").await;
    assert_eq!(pages.len(), 4);
    assert_eq!(
        pages["Old"].created_at.to_rfc3339(),
        "1000-01-01T00:00:00+00:00"
    );
    for title in ["First", "Before", "Ahead"] {
        let age = chrono::Utc::now() - pages[title].created_at;
        assert!(age.num_minutes().abs() < 10, "{title}: {age}");
    }
}

/// A new site's articles and pages hold formatted text, so an import into it keeps what a body
/// says with its markup; a site that has the types keeps them as they are.
#[corlith_db::test]
async fn a_new_site_takes_bodies_with_their_formatting(db: Db) {
    let dir = tempfile::tempdir().expect("a directory");
    let types = |app: &App| {
        let subtypes = app.context().subtypes.clone();
        async move {
            let mut found = Vec::new();
            for of in ["article", "page"] {
                let subtype = subtypes
                    .get(&name("content"), &name(of))
                    .await
                    .expect("the type");
                let body = subtype.fields.iter().find(|f| f.name.as_str() == "body");
                found.push(body.expect("a body").field_type.to_string());
            }
            found
        }
    };
    let app = AppBuilder::testing(db.clone())
        .new_site_types()
        .build()
        .await
        .expect("builds");
    assert_eq!(types(&app).await, ["formatted_text", "formatted_text"]);
    let site = Site {
        app,
        web: Arc::default(),
        dir,
    };
    let body =
        "<h2>Head</h2><p>A <strong>word</strong> and <a href=\"https://a.example/\">more</a></p>";
    site.import(&export(&page(1, "Kept", 0, body)), json!({}))
        .await
        .expect("run");
    let page = &site.items("page").await["Kept"];
    let text = page.fields["body"]["value"].as_str().expect("markup");
    for held in ["<strong>word</strong>", "https://a.example/"] {
        assert!(text.contains(held), "{held}: {text}");
    }
    drop(site);
    // The same database, by a program that would make plain ones: nothing is touched.
    let later = AppBuilder::testing(db).build().await.expect("builds");
    assert_eq!(types(&later).await, ["formatted_text", "formatted_text"]);
}
