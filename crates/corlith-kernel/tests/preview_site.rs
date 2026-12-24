//! What a site does not do once it is a preview (`[preview]`), whatever else it was given; and
//! what `preview.changes` tells whom (ARCHITECTURE "Preview environments"). The command line's
//! part is in `corlith-cli/tests/preview.rs`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Method, StatusCode, header};
use corlith_auth::{NewRole, NewUser};
use corlith_core::settings::Registration;
use corlith_core::{Error, HookBus, Result, handler_fn};
use corlith_db::Db;
use corlith_db::testing::{TestDatabase, test_database_url};
use corlith_http::testing::{TestClient, get, request};
use corlith_http::{Inertia, Props};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::{Actor, Bearer, Origin, Source};
use corlith_kernel::plugin_outside::Outbound;
use corlith_kernel::preview::{Begun, compare, compared, promote, state};
use corlith_kernel::ssr::testing::FakeRenderService;
use corlith_kernel::tools::{self, Front, Invoker, OperatorKey};
use corlith_kernel::{App, AppBuilder, AppContext, Module, Routes};
use corlith_mail::testing::MemoryTransport;
use corlith_plugin::{HostName, OutboundRequest, OutboundResponse};
use serde_json::{Value, json};

/// A way out that counts who takes it.
#[derive(Debug, Default)]
struct Counted(AtomicUsize);

#[async_trait]
impl Outbound for Counted {
    async fn resolve(&self, _: &HostName) -> Result<Vec<std::net::IpAddr>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(Vec::new())
    }

    async fn fetch(&self, _: OutboundRequest) -> Result<OutboundResponse> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(Error::plugin("no answer"))
    }
}

const ADDRESS: &str = "http://spring.localhost:8100";

/// A public page, of those the render service renders on a site that has one.
struct PublicPage;

#[async_trait]
impl Module for PublicPage {
    fn name(&self) -> &'static str {
        "page_demo"
    }
    fn version(&self) -> &'static str {
        "1.0.0"
    }
    fn dependencies(&self) -> &'static [&'static str] {
        &["system"]
    }
    fn routes(&self) -> Routes {
        Routes::new().page("/demo", |inertia: Inertia| async move {
            inertia.render("Site/Demo", Props::new()).await
        })
    }
}

fn preview(builder: AppBuilder) -> AppBuilder {
    builder.settings(|settings| {
        settings.preview.name = Some("spring".to_owned());
        settings.app.base_url = ADDRESS.to_owned();
    })
}

async fn build(builder: AppBuilder) -> App {
    builder.build().await.expect("builds")
}

/// Exploit: a preview is given a mail transport and a way out, as a copy of a site's settings
/// would give it: nobody is written to and no server is asked.
#[corlith_db::test]
async fn nothing_leaves_a_preview(db: Db) {
    let (sent, web) = (MemoryTransport::new(), Arc::new(Counted::default()));
    let app = build(preview(
        AppBuilder::testing(db.clone())
            .mail_transport(Arc::new(sent.clone()))
            .outbound(Arc::clone(&web) as Arc<dyn Outbound>),
    ))
    .await;
    let ctx = app.context();
    let to = corlith_mail::Mailbox::parse("a@example.com").expect("an address");
    let values = json!({ "site_name": "S", "reset_link": "http://x" });
    let email = ctx
        .mail
        .mailer()
        .compose("account.password_changed", to, &values, false)
        .expect("composes");
    ctx.mail.mailer().send(email).await.expect("queued");
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("runs");
    assert_eq!(sent.sent().len(), 0, "no mail left");

    let host = HostName::new("example.com").expect("a host");
    let error = ctx.outbound.resolve(&host).await.expect_err("closed");
    assert!(error.to_string().contains("preview"), "{error}");
    assert_eq!(web.0.load(Ordering::SeqCst), 0, "nobody was asked");
    // Nor is a page sent to the live site's render service: the browser renders it (seventy-eighth
    // review BS5).
    let service = FakeRenderService::start().await.expect("render service");
    let url = service.url();
    let rendered = |settings: &mut corlith_core::Settings| {
        settings.ssr.enabled = true;
        settings.ssr.url = url;
    };
    let app = build(
        preview(AppBuilder::testing(db.clone()))
            .module(PublicPage)
            .settings(rendered),
    )
    .await;
    let asked = get("/demo")
        .header(header::HOST, "spring.localhost:8100")
        .body(Body::empty())
        .expect("a request");
    let page = TestClient::new(app.router()).send(asked).await;
    assert_eq!(page.status, StatusCode::OK);
    assert_eq!(page.page().component, "Site/Demo");
    assert_eq!(service.renders(), 0, "the page was sent away");
    // Nor does it take sign-ups it could not confirm.
    let open = preview(AppBuilder::testing(db).mail_transport(Arc::new(sent)))
        .settings(|settings| settings.accounts.registration = Registration::Open)
        .build()
        .await;
    open.expect_err("sign-up needs mail");
}

/// Only what tidies up after the preview itself is registered; the same site otherwise has more.
#[corlith_db::test]
async fn no_schedule_of_a_preview_acts(db: Db) {
    let names = |app: &App| {
        let mut names = app.context().jobs.jobs().schedule_names();
        names.sort();
        names
    };
    let live = names(&build(AppBuilder::testing(db.clone())).await);
    let there = names(&build(preview(AppBuilder::testing(db))).await);
    assert!(there.iter().all(|name| live.contains(name)));
    let left_out: Vec<_> = live.iter().filter(|name| !there.contains(name)).collect();
    assert!(
        left_out.iter().any(|name| name.contains("publish")),
        "{left_out:?}"
    );
    assert!(!there.is_empty() && there.len() < live.len(), "{there:?}");
}

/// Exploit: the live site's session cookie, which a browser sends to every port of its host, comes
/// with a request for another host name: refused before it is read, and no cookie is set over it.
#[corlith_db::test]
async fn a_preview_answers_at_its_own_host_only_and_to_no_search_engine(db: Db) {
    let app = build(preview(AppBuilder::testing(db))).await;
    let mut client = TestClient::new(app.router());
    let asked = |host: &str, path: &str| {
        get(path)
            .header(header::HOST, host)
            .header(header::COOKIE, "corlith_session=live")
            .body(Body::empty())
            .expect("a request")
    };
    for host in ["localhost:8100", "localhost:8080", "spring.localhost", ""] {
        for path in ["/", "/login", "/admin"] {
            let answer = client.send(asked(host, path)).await;
            assert_eq!(
                answer.status,
                StatusCode::MISDIRECTED_REQUEST,
                "{host}{path}"
            );
            assert!(answer.header_all("set-cookie").is_empty(), "{host}{path}");
        }
    }
    let posted = request(Method::POST, "/login")
        .header(header::HOST, "localhost:8100")
        .body(Body::empty())
        .expect("a request");
    let answer = client.send_without_xsrf(posted).await;
    assert_eq!(answer.status, StatusCode::MISDIRECTED_REQUEST);

    let answer = client.send(asked("127.0.0.1:8100", "/healthz")).await;
    assert_eq!(answer.status, StatusCode::OK, "the health check");
    for path in ["/", "/nowhere", "/robots.txt"] {
        let answer = client.send(asked("spring.localhost:8100", path)).await;
        assert_ne!(answer.status, StatusCode::MISDIRECTED_REQUEST, "{path}");
        assert_eq!(answer.header("x-robots-tag"), Some("noindex, nofollow"));
    }
    let robots = client
        .send(asked("spring.localhost:8100", "/robots.txt"))
        .await;
    assert_eq!(robots.text(), "User-agent: *\nDisallow: /\n");
    let page = client.send(asked("spring.localhost:8100", "/login")).await;
    assert_eq!(page.page().props["site"]["preview"], "spring");
}

/// A site that is no preview answers as before.
#[corlith_db::test]
async fn a_live_site_is_as_it_was(db: Db) {
    let app = build(AppBuilder::testing(db)).await;
    let mut client = TestClient::new(app.router());
    let robots = client.get("/robots.txt").await;
    assert_eq!(robots.status, StatusCode::OK);
    assert!(
        !robots.text().contains("Disallow: /\n"),
        "{}",
        robots.text()
    );
    let answer = client.get("/").await;
    assert_eq!(answer.header("x-robots-tag"), None);
    assert!(answer.page().props["site"].get("preview").is_none());
}

/// A token's invoker of a new account that holds `permissions`.
async fn caller(ctx: &AppContext, name: &str, permissions: &[&str]) -> Invoker {
    let by = corlith_auth::testing::authorized();
    let role = NewRole {
        name: name.to_owned(),
        label: name.to_owned(),
        position: 0,
        is_admin: false,
    };
    ctx.roles.create(&by, role).await.expect("role");
    ctx.roles
        .set_permissions(&by, name, permissions.iter().copied())
        .await
        .expect("grants");
    let new = NewUser::new(
        name,
        format!("{name}@example.com"),
        "correct horse battery staple",
    );
    let user = ctx.users.create(&by, new).await.expect("user");
    ctx.users
        .assign_roles(&by, user.id, [name])
        .await
        .expect("roles");
    let principal = ctx
        .access
        .principal_for(Some(user.id))
        .await
        .expect("principal");
    let origin = Origin::testing(Bearer::Token, false);
    let actor = Actor::for_request(&principal, origin, Source::Api);
    Invoker::of(principal, actor, Front::Api)
}

async fn run(ctx: &AppContext, invoker: &Invoker, tool: &str, input: Value) -> Result<Value> {
    tools::run(ctx, invoker, tool, input, tools::Flags::default())
        .await
        .map(|ran| ran.output)
}

/// Exploit: an agent asks a preview what changed, and learns of nothing it may not see: not of an
/// unpublished item, nor of a hidden field, nor of configuration it does not administer. It
/// cannot compare with the live site, nor promote: neither takes any actor but the operator.
#[corlith_db::test]
async fn an_agent_reads_the_changes_it_may_see_and_brings_nothing(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let file = dir.path().join("begun.json");
    let from = file.clone();
    let app = build(preview(AppBuilder::testing(db)).settings(|settings| {
        settings.preview.made_from = Some(from);
    }))
    .await;
    let ctx = app.context();
    let key = OperatorKey::testing();
    let operator = Invoker::operator(&key);
    let begun = state::of(ctx, &Actor::operator(&key)).await.expect("read");
    let begun = Begun {
        preview: begun.clone(),
        live: begun,
    };
    begun.write(&file).expect("writes");
    ctx.hooks.register(
        "entity.content.article.view_fields",
        "test",
        HookBus::DEFAULT_PRIORITY,
        handler_fn(|payload: Value| async move {
            // The operator has no account.
            let operator = payload["context"]["account"].is_null();
            Ok(if operator {
                json!({})
            } else {
                json!({ "hidden": ["body"] })
            })
        }),
    );
    for (title, key) in [("Open", "open"), ("Closed", "closed")] {
        let values = json!({ "body": "Words" });
        let new = json!({ "type": "article", "title": title, "key": key, "values": values });
        run(ctx, &operator, "content.create", new)
            .await
            .expect("made");
    }
    let open = json!({ "type": "article", "id": "key:open" });
    run(ctx, &operator, "content.publish", open)
        .await
        .expect("published");
    let set = json!({ "name": "system.site", "value": "Spring", "key": "name" });
    let sure = tools::Flags {
        confirmed: true,
        ..tools::Flags::default()
    };
    tools::run(ctx, &operator, "config.set", set, sure)
        .await
        .expect("set");

    let told = |changes: &Value| -> Vec<String> {
        let all = changes["changes"].as_array().expect("changes");
        let name = |change: &Value| change["name"].as_str().expect("a name").to_owned();
        all.iter().map(name).collect()
    };
    let all = run(ctx, &operator, "preview.changes", json!({}))
        .await
        .expect("told");
    assert_eq!(
        told(&all),
        [
            "config:system.site",
            "content/article/open",
            "content/article/closed"
        ]
    );
    let reader = caller(ctx, "reader", &["content.view_published"]).await;
    let seen = run(ctx, &reader, "preview.changes", json!({}))
        .await
        .expect("told");
    assert_eq!(told(&seen), ["content/article/open"]);
    assert!(!seen.to_string().contains("Open"), "{seen}");
    assert!(all.to_string().contains("fields.body"), "{all}");
    assert!(!seen.to_string().contains("fields.body"), "hidden: {seen}");
    // Every account may view what is published, by the role it has for being signed in.
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            "authenticated",
            [""; 0],
        )
        .await
        .expect("taken away");
    let nobody = caller(ctx, "nobody", &["term.view_published"]).await;
    let refused = run(ctx, &nobody, "preview.changes", json!({})).await;
    assert!(
        matches!(refused, Err(Error::AccessDenied(_))),
        "{refused:?}"
    );

    for hidden in [
        compared([ctx, ctx], reader.actor(), &begun).await.map(drop),
        state::of(ctx, reader.actor()).await.map(drop),
        promote::plan(
            [ctx, ctx],
            &reader,
            promote::Origin {
                id: uuid::Uuid::now_v7(),
                name: "spring".to_owned(),
            },
            (&[] as &[compare::Change], &begun.preview),
            &promote::Choice::default(),
        )
        .await
        .map(drop),
    ] {
        assert!(matches!(hidden, Err(Error::AccessDenied(_))), "{hidden:?}");
    }
}

/// Two sites that begin alike, the second in a database of its own.
struct Two {
    preview: App,
    live: App,
    other: TestDatabase,
    begun: Begun,
}

impl Two {
    async fn new(db: Db) -> Self {
        let url = test_database_url().expect("a URL");
        let other = TestDatabase::create(&url).await.expect("made");
        let live = build(AppBuilder::testing(db)).await;
        let there = build(preview(AppBuilder::testing(other.db()))).await;
        let actor = Actor::operator(&OperatorKey::testing());
        let begun = Begun {
            preview: state::of(there.context(), &actor).await.expect("read"),
            live: state::of(live.context(), &actor).await.expect("read"),
        };
        Self {
            preview: there,
            live,
            other,
            begun,
        }
    }

    fn contexts(&self) -> [&AppContext; 2] {
        [self.preview.context(), self.live.context()]
    }

    async fn plan(&self, delete: &[&str]) -> promote::Plan {
        let operator = Invoker::operator(&OperatorKey::testing());
        let compared = compared(self.contexts(), operator.actor(), &self.begun)
            .await
            .expect("compared");
        let origin = promote::Origin {
            id: uuid::Uuid::now_v7(),
            name: "spring".to_owned(),
        };
        let choice = promote::Choice {
            only: Vec::new(),
            delete: delete.iter().map(|name| (*name).to_owned()).collect(),
        };
        let found = (compared.changes.as_slice(), &compared.now);
        promote::plan(self.contexts(), &operator, origin, found, &choice)
            .await
            .expect("planned")
    }

    async fn run(&self, plan: &promote::Plan) -> (Result<()>, promote::Done) {
        let operator = Invoker::operator(&OperatorKey::testing());
        let mut done = promote::Done::default();
        let ran = promote::run(self.live.context(), &operator, plan, &mut done).await;
        (ran, done)
    }

    async fn end(self) {
        drop((self.preview, self.live));
        self.other.drop_database().await.expect("dropped");
    }
}

/// As the operator, confirmed.
async fn operate(ctx: &AppContext, tool: &str, input: Value) -> Value {
    let sure = tools::Flags {
        confirmed: true,
        ..tools::Flags::default()
    };
    let operator = Invoker::operator(&OperatorKey::testing());
    tools::run(ctx, &operator, tool, input, sure)
        .await
        .unwrap_or_else(|error| panic!("{tool}: {error}"))
        .output
}

/// Exploit: the live site changes between the plan and the run of it. Nothing is written over a
/// change the plan did not read: not a document, not an item, not a deletion's set.
#[corlith_db::test]
async fn what_changed_since_the_plan_is_not_written_over(db: Db) {
    let mut two = Two::new(db).await;
    let [there, live] = two.contexts();
    let name = |name: &str| json!({ "name": "system.site", "value": name, "key": "name" });
    operate(there, "config.set", name("From the preview")).await;
    let plan = two.plan(&[]).await;
    operate(live, "config.set", name("Meanwhile")).await;
    let (ran, done) = two.run(&plan).await;
    assert!(matches!(ran, Err(Error::Conflict(_))), "{ran:?}");
    assert!(done.documents.is_empty());
    let site = operate(live, "config.get", json!({ "name": "system.site" })).await;
    assert!(site.to_string().contains("Meanwhile"), "{site}");
    // Both changed it now, so another plan leaves it.
    let again = two.plan(&[]).await;
    assert!(again.is_empty() && again.report.conflicts.len() == 1);

    // A new item under an id that is taken meanwhile: the save refuses it.
    let new = json!({ "type": "article", "title": "New", "key": "new" });
    operate(there, "content.create", new.clone()).await;
    let plan = two.plan(&[]).await;
    assert!(!plan.is_empty());
    operate(live, "content.create", new).await;
    let (ran, done) = two.run(&plan).await;
    ran.expect_err("the key is taken");
    assert!(done.items.is_empty());

    // An item both sites have, changed on the live one after the plan read it.
    let old = json!({ "type": "article", "title": "Old", "key": "old" });
    operate(there, "content.create", old).await;
    let plan = two.plan(&[]).await;
    let (_, done) = two.run(&plan).await;
    let mut begun = two.begun.clone();
    let now = state::of(there, &Actor::operator(&OperatorKey::testing()))
        .await
        .expect("read");
    done.settle([&mut begun.preview, &mut begun.live], &now);
    two.begun = begun;
    let [there, live] = two.contexts();
    let called = |title: &str| json!({ "type": "article", "id": "key:old", "title": title });
    operate(there, "content.update", called("Old, tried")).await;
    let plan = two.plan(&[]).await;
    assert!(!plan.is_empty());
    operate(live, "content.update", called("Old, live")).await;
    let (ran, done) = two.run(&plan).await;
    assert!(matches!(ran, Err(Error::Conflict(_))), "{ran:?}");
    assert!(done.items.is_empty());
    let old = json!({ "type": "article", "id": "key:old" });
    let shown = operate(live, "content.show", old.clone()).await;
    assert_eq!(shown["title"], "Old, live");

    // One to delete, changed on the live site after the plan read it.
    two.begun.live = state::of(live, &Actor::operator(&OperatorKey::testing()))
        .await
        .expect("read");
    let [there, live] = two.contexts();
    operate(there, "content.delete", old.clone()).await;
    let plan = two.plan(&["content/article/old"]).await;
    assert!(!plan.is_empty());
    operate(live, "content.update", called("Old, live again")).await;
    let (ran, done) = two.run(&plan).await;
    assert!(matches!(ran, Err(Error::Conflict(_))), "{ran:?}");
    assert!(done.deleted.is_empty());
    let shown = operate(live, "content.show", old).await;
    assert_eq!(shown["title"], "Old, live again");
    two.end().await;
}

/// The run is recorded when it starts and when it ends, also when it stops, with the digest.
#[corlith_db::test]
async fn a_promotion_is_recorded_from_its_start(db: Db) {
    let two = Two::new(db).await;
    let [there, live] = two.contexts();
    let new = json!({ "type": "article", "title": "Secretly titled", "key": "new" });
    operate(there, "content.create", new).await;
    let plan = two.plan(&[]).await;
    let (ran, done) = two.run(&plan).await;
    ran.expect("ran");
    assert_eq!(done.revisions.len(), 1);
    let (again, _) = two.run(&plan).await;
    again.expect_err("it is there already");
    let input = json!({ "log": "audit", "limit": 50 });
    let listed = operate(live, "log.list", input).await;
    let mut log = String::new();
    for record in listed["records"].as_array().expect("records") {
        if record["what"] == "preview.promote" {
            let shown = json!({ "id": record["id"], "log": "audit" });
            log += &operate(live, "log.show", shown).await.to_string();
        }
    }
    for phase in ["started", "completed", "failed"] {
        assert!(log.contains(phase), "{phase}: {log}");
    }
    assert!(log.contains(&plan.report.digest), "{log}");
    assert!(!log.contains("Secretly titled"), "{log}");
    two.end().await;
}
