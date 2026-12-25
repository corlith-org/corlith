//! Kernel integration: module wiring and install idempotency, build failures, the
//! principal extractor, shared props, entity access, the plugin host and state store, and
//! the production (Postgres-session) build path.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use axum::extract::State;
use axum::http::{Request, StatusCode};
use axum::response::Response;
use corlith_auth::{NewUser, Principal as AuthPrincipal};
use corlith_core::{Error, Identifier, Permission, Result, handler_fn};
use corlith_db::Backend;
use corlith_db::Db;
use corlith_db::schema::{Column, Migration, Step, Table, Type};
use corlith_db::sea_query::{Expr, Func, Query};
use corlith_entity::{EntityData, EntityQuery, NewEntity, RevisionMeta, Subtype};
use corlith_http::testing::{TestClient, assert_inertia_component};
use corlith_http::vite::Vite;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::host::{KernelHost, config_prefix, kv_namespace, plugin_principal};
use corlith_kernel::plugins::{PluginStateTable, stored_revision};
use corlith_kernel::{
    App, AppBuilder, AppContext, EntityEdit, MenuItem, Module, Operation, Principal, Registrar,
    Routes, Target, resolve_principal,
};
use corlith_plugin::host::{Host, OutboundRequest};
use corlith_plugin::{HostName, PluginState, PluginStateStore};
use serde_json::{Value, json};

const PASSWORD: &str = "correct horse battery staple";

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

struct Demo {
    installs: Arc<AtomicUsize>,
}

const DEMO_MIGRATIONS: &[Migration] = &[Migration::new(
    "demo",
    "0001_items",
    &[Step::CreateTable(
        Table::new("demo_items")
            .columns(&[Column::new("id", Type::Int)])
            .primary_key(&["id"]),
    )],
)];

async fn demo_page(
    State(ctx): State<AppContext>,
    principal: Principal,
    again: Principal,
    inertia: Inertia,
) -> std::result::Result<Response, HttpError> {
    principal.require("demo.use")?;
    assert_eq!(principal.user_id(), again.user_id());
    inertia
        .render("Demo", Props::new().value("site", ctx.site().await?.name))
        .await
}

#[async_trait]
impl Module for Demo {
    fn name(&self) -> &'static str {
        "demo"
    }
    fn version(&self) -> &'static str {
        "1.2.3"
    }
    fn dependencies(&self) -> &'static [&'static str] {
        &["system"]
    }
    fn migrations(&self) -> &'static [Migration] {
        DEMO_MIGRATIONS
    }
    fn permissions(&self) -> Vec<Permission> {
        vec![Permission::new("demo", "demo.use", "Use the demo")]
    }
    fn register(&self, registrar: &mut Registrar) {
        registrar
            .entity_type("product", "Product")
            .menu_item(MenuItem::new("demo", "Demo", "/demo").requires("demo.use"))
            .hook(
                corlith_kernel::HOOK_PAGE_PROPS,
                0,
                handler_fn(|mut props: Value| async move {
                    props["demo"] = json!(true);
                    props["demo_saw_auth"] = json!(props.get("auth").is_some());
                    Ok(props)
                }),
            );
    }
    fn routes(&self) -> Routes {
        Routes::new().get("/demo", demo_page)
    }
    async fn install(&self, ctx: &AppContext) -> Result<()> {
        self.installs.fetch_add(1, Ordering::SeqCst);
        ctx.roles
            .grant(
                &corlith_auth::testing::authorized(),
                "authenticated",
                "demo.use",
            )
            .await
    }
}

async fn demo_app(db: Db, installs: &Arc<AtomicUsize>) -> App {
    AppBuilder::testing(db)
        .module(Demo {
            installs: Arc::clone(installs),
        })
        .build()
        .await
        .expect("builds")
}

#[corlith_db::test]
async fn modules_are_wired_and_installed_once(db: Db) {
    let installs = Arc::new(AtomicUsize::new(0));
    let app = demo_app(db.clone(), &installs).await;
    let ctx = app.context();
    assert_eq!(installs.load(Ordering::SeqCst), 1);
    db.execute(
        &Query::insert()
            .into_table("demo_items")
            .columns(["id"])
            .values_panic([1.into()])
            .to_owned(),
    )
    .await
    .expect("migration ran");
    assert!(ctx.permissions.contains("demo.use"));
    assert!(
        ctx.permissions.contains("product.view_published"),
        "entity type permissions"
    );
    assert!(
        ctx.permissions.contains("content.article.edit_own"),
        "default subtypes"
    );
    assert_eq!(ctx.site().await.expect("site").name, "Corlith");

    // Rebuilding on the same database neither re-migrates nor re-installs.
    let again = demo_app(db.clone(), &installs).await;
    assert_eq!(installs.load(Ordering::SeqCst), 1);
    drop(again);

    ctx.users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new("member", "member@example.com", PASSWORD),
        )
        .await
        .expect("user");
    let mut client = TestClient::new(app.router());
    let response = client.inertia_get("/demo").await;
    assert_eq!(response.status, StatusCode::FOUND);
    client.get("/demo").await;
    let login = corlith_http::testing::inertia(axum::http::Method::POST, "/login", None)
        .body(axum::body::Body::empty())
        .expect("request");
    // No login route without the admin module: the fallback renders 404.
    assert_eq!(client.send(login).await.status, StatusCode::NOT_FOUND);
}

#[corlith_db::test]
async fn shared_props_menu_and_principal(db: Db) {
    let installs = Arc::new(AtomicUsize::new(0));
    let app = demo_app(db, &installs).await;
    let ctx = app.context();
    let member = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new("member", "member@example.com", PASSWORD),
        )
        .await
        .expect("user");

    // Sign the user in through a route of our own (the kernel has no login page).
    let router = app.router();
    let mut client = TestClient::new(router);
    let page = client.inertia_get("/nothing-here").await;
    assert_eq!(page.status, StatusCode::NOT_FOUND);
    let error = assert_inertia_component(&page, "Error");
    assert_eq!(
        error.props["demo"],
        json!(true),
        "module hook extends shared props"
    );
    assert_eq!(
        error.props["demo_saw_auth"],
        json!(false),
        "page.props handlers are not shown who the visitor is"
    );
    assert!(error.props["auth"].is_object(), "auth is still shared");
    assert_eq!(error.props["menu"], json!([]));

    let parts = Request::new(()).into_parts().0;
    let anonymous = resolve_principal(ctx, &parts).await.expect("resolves");
    assert!(!anonymous.is_authenticated());
    assert!(anonymous.can("content.view_published"));

    let principal = ctx
        .access
        .principal_for(Some(member.id))
        .await
        .expect("principal");
    assert_eq!(ctx.menu.tree(&principal).len(), 1);
    let auth = corlith_kernel::shared::auth_prop(&principal);
    // Every signed-in user may write plain and basic text (the text module's grants) and
    // change their own account card (the cards module's).
    assert_eq!(
        auth["permissions"],
        json!([
            "cards.edit_own",
            "content.view_published",
            "demo.use",
            "languages.choose",
            "term.view_published",
            "text.format.basic.use",
            "text.format.plain.use"
        ])
    );
    let admin = AuthPrincipal {
        is_admin: true,
        ..principal
    };
    assert_eq!(
        corlith_kernel::shared::auth_prop(&admin)["permissions"],
        json!([])
    );
}

struct Broken;

impl Module for Broken {
    fn name(&self) -> &'static str {
        "broken"
    }
    fn version(&self) -> &'static str {
        "0.0.1"
    }
    fn register(&self, registrar: &mut Registrar) {
        registrar.entity_type("content", "Taken");
    }
}

struct Orphan;

impl Module for Orphan {
    fn name(&self) -> &'static str {
        "orphan"
    }
    fn version(&self) -> &'static str {
        "0.0.1"
    }
    fn dependencies(&self) -> &'static [&'static str] {
        &["missing"]
    }
}

#[corlith_db::test]
async fn build_failures_are_reported(db: Db) {
    let error = AppBuilder::testing(db.clone())
        .module(Broken)
        .build()
        .await
        .expect_err("conflict");
    assert!(
        error
            .to_string()
            .contains("module `broken` failed to register"),
        "{error}"
    );
    let error = AppBuilder::testing(db.clone())
        .module(Orphan)
        .build()
        .await
        .expect_err("missing");
    assert!(error.to_string().contains("`missing`"), "{error}");
    let error = AppBuilder::testing(db)
        .settings(|s| s.app.base_url = "http://x/".into())
        .build()
        .await
        .expect_err("invalid settings");
    assert!(matches!(error, Error::Config(_)));
}

#[corlith_db::test]
async fn entity_access_decisions(db: Db) {
    let app = AppBuilder::testing(db).build().await.expect("builds");
    let ctx = app.context();
    let owner = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new("owner", "owner@example.com", PASSWORD),
        )
        .await
        .expect("user");
    let mut principal = ctx
        .access
        .principal_for(Some(owner.id))
        .await
        .expect("principal");
    let content = name("content");
    let article = name("article");
    let edit = EntityEdit {
        title: "Mine".into(),
        published: false,
        fields: serde_json::Map::new(),
    };

    // No create permission: a user is denied, an anonymous visitor must log in.
    let denied = ctx
        .entity_access
        .create(&principal, content.clone(), article.clone(), edit.clone())
        .await;
    assert!(matches!(denied, Err(Error::AccessDenied(_))));
    let anonymous = ctx.access.principal_for(None).await.expect("anonymous");
    let denied = ctx
        .entity_access
        .create(&anonymous, content.clone(), article.clone(), edit.clone())
        .await;
    assert!(matches!(denied, Err(Error::Unauthenticated)));

    principal.permissions.extend([
        "content.article.create".to_owned(),
        "content.article.edit_own".to_owned(),
    ]);
    let created = ctx
        .entity_access
        .create(&principal, content.clone(), article.clone(), edit.clone())
        .await
        .expect("created");
    assert_eq!(created.owner_id, Some(owner.id));
    let target = Target::entity(&created);
    assert!(
        ctx.entity_access
            .permitted(&principal, Operation::View, &target),
        "owners see their drafts"
    );
    assert!(
        !ctx.entity_access
            .permitted(&anonymous, Operation::View, &target)
    );
    assert!(
        !ctx.entity_access
            .permitted(&principal, Operation::Delete, &target)
    );
    assert!(matches!(
        ctx.entity_access
            .load(&anonymous, created.id, Operation::View)
            .await,
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        ctx.entity_access.delete(&principal, created.id).await,
        Err(Error::AccessDenied(_))
    ));
    let updated = ctx
        .entity_access
        .update(
            &principal,
            created.id,
            created.revision_id,
            EntityEdit {
                title: "Renamed".into(),
                ..edit
            },
        )
        .await
        .expect("updated");
    let reverted = ctx
        .entity_access
        .revert(&principal, created.id, created.revision_id)
        .await
        .expect("reverted");
    assert_eq!(reverted.title, "Mine");
    assert_ne!(updated.revision_id, reverted.revision_id);
    // Lists are restricted in the database: the anonymous visitor sees no draft, and the
    // total agrees; the owner sees it.
    let anonymous_list = ctx
        .entity_access
        .query(&anonymous, EntityQuery::new(content.clone()))
        .await
        .expect("list");
    assert!(anonymous_list.items.iter().all(|e| e.id != reverted.id));
    assert_eq!(anonymous_list.total, anonymous_list.items.len() as u64);
    let own_list = ctx
        .entity_access
        .query(&principal, EntityQuery::new(content.clone()))
        .await
        .expect("list");
    assert!(own_list.items.iter().any(|e| e.id == reverted.id));

    // Subtypes deleted behind the kernel's back disappear on the next sync.
    ctx.subtypes
        .delete(&content, &name("page"))
        .await
        .expect("deleted");
    assert!(ctx.permissions.contains("content.page.create"));
    ctx.entity_access.sync_permissions().await.expect("sync");
    assert!(!ctx.permissions.contains("content.page.create"));
    let subtype = Subtype::new(content, name("note"), "Note");
    ctx.entity_access
        .create_subtype(
            &corlith_kernel::governance::Actor::testing_system(),
            subtype,
        )
        .await
        .expect("created");
    assert!(ctx.permissions.contains("content.note.delete_any"));
}

#[corlith_db::test]
async fn host_reaches_the_real_services_in_the_plugin_namespace(db: Db) {
    let app = AppBuilder::testing(db).build().await.expect("builds");
    let ctx = app.context();
    let host = KernelHost::new(ctx.entities.clone(), ctx.config.clone(), ctx.kv.clone());
    let hello = name("hello");
    let other = name("other");

    host.kv_set(&hello, "greeting", "hi").await.expect("set");
    host.kv_set(&hello, "count", "1").await.expect("set");
    assert_eq!(
        host.kv_get(&hello, "greeting")
            .await
            .expect("get")
            .as_deref(),
        Some("hi")
    );
    assert_eq!(
        host.kv_get(&other, "greeting").await.expect("get"),
        None,
        "namespaced"
    );
    assert_eq!(host.kv_list(&hello, "", 1).await.expect("list"), ["count"]);
    host.kv_delete(&hello, "count").await.expect("delete");
    assert_eq!(
        host.kv_list(&hello, "", 10).await.expect("list"),
        ["greeting"]
    );
    ctx.kv
        .namespace(kv_namespace(&hello).expect("namespace"))
        .set("json", &json!({ "a": 1 }))
        .await
        .expect("set");
    assert_eq!(
        host.kv_get(&hello, "json").await.expect("get").as_deref(),
        Some(r#"{"a":1}"#)
    );
    let long = name(&"x".repeat(60));
    assert!(host.kv_get(&long, "k").await.is_err(), "namespace too long");

    ctx.config
        .set("plugin.hello.greeting", &json!("Hey"))
        .await
        .expect("config");
    ctx.config
        .set("plugin.other.greeting", &json!("No"))
        .await
        .expect("config");
    assert_eq!(
        host.config_get(&hello, "greeting").await.expect("get"),
        Some(json!("Hey"))
    );
    assert_eq!(host.config_get(&hello, "missing").await.expect("get"), None);
    assert!(host.config_get(&hello, "../other").await.is_err());
    assert_eq!(config_prefix(&hello), "plugin.hello");

    let content = name("content");
    let saved = host
        .entity_save(&hello, &content, json!({ "subtype": "article", "title": "From plugin", "status": true, "fields": { "body": "B" } }))
        .await
        .expect("created");
    let id = saved["id"].as_str().expect("id").to_owned();
    let fetched = host
        .entity_get(&hello, &content, &id)
        .await
        .expect("get")
        .expect("found");
    assert_eq!(fetched["title"], json!("From plugin"));
    assert_eq!(
        host.entity_get(&hello, &name("term"), &id)
            .await
            .expect("get"),
        None,
        "type checked"
    );
    assert_eq!(
        host.entity_get(&hello, &content, "not-a-uuid")
            .await
            .expect("get"),
        None
    );
    let revisions = ctx
        .entities
        .revisions(fetched["id"].as_str().expect("id").parse().expect("uuid"))
        .await
        .expect("revisions");
    assert_eq!(revisions[0].log, "Saved by plugin hello");

    let updated = host
        .entity_save(&hello, &content, json!({ "id": id, "title": "Changed" }))
        .await
        .expect("updated");
    assert_eq!(updated["title"], json!("Changed"));
    assert_eq!(
        updated["fields"],
        json!({ "body": "B" }),
        "unspecified keys kept"
    );
    let stale = host
        .entity_save(
            &hello,
            &content,
            json!({ "id": id, "revision_id": saved["revision_id"], "title": "Stale" }),
        )
        .await;
    assert!(matches!(stale, Err(Error::Conflict(_))));
    let invalid = host
        .entity_save(
            &hello,
            &content,
            json!({ "subtype": "article", "title": "" }),
        )
        .await;
    assert!(
        matches!(invalid, Err(Error::Validation(_))),
        "subtype validation applies"
    );
    for bad in [
        json!([]),
        json!({ "title": "no subtype" }),
        json!({ "id": id, "revision_id": 5 }),
        json!({ "id": id, "status": "yes" }),
    ] {
        assert!(
            host.entity_save(&hello, &content, bad.clone())
                .await
                .is_err(),
            "{bad}"
        );
    }
    assert!(matches!(
        host.entity_save(
            &hello,
            &content,
            json!({ "id": uuid::Uuid::now_v7().to_string() })
        )
        .await,
        Err(Error::NotFound(_))
    ));

    let page = host
        .entity_query(&hello, &content, json!({ "subtype": "article", "status": true, "title_contains": "chan", "limit": 5, "offset": 0 }))
        .await
        .expect("query");
    assert_eq!(page["total"], json!(1));
    assert_eq!(page["limit"], json!(5));
    let all = host
        .entity_query(&hello, &content, Value::Null)
        .await
        .expect("query");
    assert_eq!(all["total"], json!(1));
    assert!(
        host.entity_query(&hello, &content, json!({ "unknown": 1 }))
            .await
            .is_err()
    );

    // A plugin without `entity:write:content` granted deletes nothing (review L3: the
    // kernel authorizes plugin deletes against the plugin's own grant).
    assert!(matches!(
        host.entity_delete(&hello, &content, &id).await,
        Err(Error::AccessDenied(_))
    ));
    ctx.entities
        .delete(uuid::Uuid::parse_str(&id).expect("id"))
        .await
        .expect("deleted");
    assert!(matches!(
        host.entity_delete(&hello, &content, &id).await,
        Err(Error::NotFound(_))
    ));

    let refused = host
        .http_fetch(
            &hello,
            OutboundRequest {
                method: "GET".into(),
                url: "http://unreachable.test:9/".into(),
                host: HostName::new("unreachable.test").expect("host"),
                addresses: vec!["127.0.0.1:9".parse().expect("address")],
                headers: Vec::new(),
                body: Vec::new(),
                max_response_bytes: 1024,
                timeout: Duration::from_millis(500),
                allow_http: true,
            },
        )
        .await;
    assert!(refused.is_err(), "nothing listens there");
}

#[corlith_db::test]
async fn plugin_state_and_principal(db: Db) {
    let app = AppBuilder::testing(db.clone())
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    // The raw pool: modules' `ctx.db` cannot write the plugin state.
    let store = PluginStateTable::new(db.clone());
    assert!(
        PluginStateTable::new(ctx.db.clone())
            .save(&PluginState::default())
            .await
            .is_err()
    );
    assert_eq!(store.load().await.expect("load"), PluginState::default());
    assert_eq!(store.seen(), 0);
    store.save(&PluginState::default()).await.expect("save");
    assert_eq!(store.seen(), 1);
    assert_eq!(stored_revision(&db).await.expect("revision"), 1);
    // A second store that loaded the same revision loses the race after the first saves.
    let other = PluginStateTable::new(db.clone());
    other.load().await.expect("load");
    store
        .save(&PluginState::default())
        .await
        .expect("save again");
    let stale = other
        .save(&PluginState::default())
        .await
        .expect_err("stale");
    assert!(matches!(stale, corlith_core::Error::Conflict(_)), "{stale}");
    // A store that never loaded cannot create the row a second time either.
    let fresh = PluginStateTable::new(db.clone());
    assert!(fresh.save(&PluginState::default()).await.is_err());
    db.execute(
        &Query::update()
            .table("plugin_state")
            .value("state", json!("not a state"))
            .to_owned(),
    )
    .await
    .expect("corrupt");
    assert!(store.load().await.is_err(), "malformed state is an error");

    let anonymous = ctx.access.principal_for(None).await.expect("anonymous");
    let plugin = plugin_principal(&ctx.permissions, &anonymous);
    assert_eq!(plugin.user_id, None);
    // `content.view_published` and `term.view_published`: the anonymous role's grants.
    assert_eq!(plugin.permissions.len(), 2);
    let admin = AuthPrincipal {
        is_admin: true,
        ..anonymous
    };
    let plugin = plugin_principal(&ctx.permissions, &admin);
    assert_eq!(
        plugin.permissions.len(),
        ctx.permissions.all().len(),
        "admins hold every permission"
    );
}

#[corlith_db::test]
async fn production_build_path(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let build = dir.path().join("build");
    std::fs::create_dir_all(&build).expect("dir");
    std::fs::write(build.join("robots.txt"), "User-agent: *").expect("file");
    let plugins = dir.path().join("plugins");
    let app = App::builder(corlith_core::Settings::default())
        .db(db.clone())
        .vite(Vite::dev("http://localhost:5173"))
        .settings(|s| {
            s.assets.build_dir = build.clone();
            s.plugins.dir = plugins.clone();
            s.ai.api_key = Some("test-key".into());
        })
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    assert!(ctx.assistant.is_some(), "configured from ai.api_key");
    assert!(
        format!("{:?}", App::builder(corlith_core::Settings::default())).contains("AppBuilder")
    );

    let mut client = TestClient::new(app.router());
    let response = client.get("/missing").await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
    assert!(
        client.cookie("corlith_session").is_none(),
        "an error page starts no session"
    );
    // The refusal of a post without a token starts one.
    let refused = client.post_form("/missing", &[]).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert!(
        client.cookie("corlith_session").is_some(),
        "database sessions"
    );
    let table = match db.backend() {
        Backend::Postgres => Query::select()
            .expr(Func::count(Expr::val(1)))
            .from(("tower_sessions", "session"))
            .to_owned(),
        _ => Query::select()
            .expr(Func::count(Expr::val(1)))
            .from("tower_sessions")
            .to_owned(),
    };
    let (stored,): (i64,) = db.fetch_one(&table).await.expect("session table");
    assert!(stored >= 1);
    let asset = client.get("/build/robots.txt").await;
    assert_eq!(asset.status, StatusCode::OK);
    assert_eq!(asset.text(), "User-agent: *");
    assert_eq!(asset.header("x-content-type-options"), Some("nosniff"));

    // Without a Vite manifest the build fails with a configuration error.
    let error = App::builder(corlith_core::Settings::default())
        .db(db)
        .settings(|s| {
            s.assets.build_dir = dir.path().join("nothing");
            s.plugins.dir = plugins.clone();
        })
        .build()
        .await
        .expect_err("no manifest");
    assert!(matches!(error, Error::Config(_)));

    // Entities created directly are unaffected by the HTTP layer.
    ctx.entities
        .create(
            NewEntity::new(name("content"), name("article"), EntityData::new("x")),
            RevisionMeta::default(),
        )
        .await
        .expect("created");
}

#[corlith_db::test]
async fn setup_migrates_and_installs_without_http_and_reports_it(db: Db) {
    let dir = tempfile::tempdir().expect("tempdir");
    let installs = Arc::new(AtomicUsize::new(0));
    let builder = || {
        App::builder(corlith_core::Settings::default())
            .db(db.clone())
            .module(Demo {
                installs: Arc::clone(&installs),
            })
            // No Vite manifest exists here: setup does not need one.
            .settings(|s| {
                s.assets.build_dir = dir.path().join("no-build");
                s.plugins.dir = dir.path().join("plugins");
            })
    };
    let first = builder().setup().await.expect("sets up");
    let report = first.report();
    assert!(
        report
            .migrations
            .iter()
            .any(|m| m.provider == "demo" && m.name == "0001_items")
    );
    assert_eq!(
        report.installed_modules,
        [
            "entity",
            "auth",
            "system",
            "jobs",
            "mail",
            "cache",
            "text",
            "media",
            "paths",
            "api",
            "display",
            "terms",
            "composition",
            "design",
            "editorial",
            "language",
            "themes",
            "listings",
            "stages",
            "search",
            "events",
            "cards",
            "plugin_services",
            "demo"
        ]
    );
    assert!(first.context().roles.get("authenticated").await.is_ok());

    let again = builder().setup().await.expect("idempotent");
    assert_eq!(again.report(), &corlith_kernel::SetupReport::default());
    assert_eq!(installs.load(Ordering::SeqCst), 1);

    let built = AppBuilder::testing(db).build().await.expect("builds");
    assert!(built.report().migrations.is_empty(), "already migrated");
}

#[corlith_db::test]
async fn health_check_reflects_the_database(db: Db) {
    let app = AppBuilder::testing(db.clone())
        .build()
        .await
        .expect("builds");
    let mut client = TestClient::new(app.router());
    let ok = client.get(corlith_kernel::HEALTH_PATH).await;
    assert_eq!(ok.status, StatusCode::OK);
    assert_eq!(ok.text(), "ok");
    assert_eq!(ok.header("x-content-type-options"), Some("nosniff"));
    assert!(
        client.cookie("corlith_session").is_none(),
        "probes never start a session"
    );

    db.close().await;
    let down = client.get(corlith_kernel::HEALTH_PATH).await;
    assert_eq!(down.status, StatusCode::SERVICE_UNAVAILABLE);
}

/// Sixty-fourth review BE1: connections closed under a statement are counted where an operator
/// looks (MySQL and MariaDB; the drivers of the others see to it themselves).
#[corlith_db::test]
async fn the_health_check_counts_connections_closed_under_a_statement(db: Db) {
    if db.dialect() != corlith_db::Dialect::MySql {
        return;
    }
    let app = AppBuilder::testing(db.clone())
        .build()
        .await
        .expect("builds");
    let mut client = TestClient::new(app.router());
    let ok = client.get(corlith_kernel::HEALTH_PATH).await;
    assert_eq!(ok.text(), "ok");
    // A transaction whose session ends under it: the test's own, ended by its number.
    let none = std::iter::empty::<corlith_db::sea_query::Value>();
    let id = corlith_db::frag(db.dialect(), "CAST(CONNECTION_ID() AS SIGNED)", none).expect("sql");
    let id = corlith_db::sea_query::Query::select().expr(id).to_owned();
    let mut tx = db.begin().await.expect("transaction");
    let (session,): (i64,) = tx.fetch_one(&id).await.expect("its number");
    corlith_db::testing::execute_raw(&db, &format!("KILL CONNECTION {session}"))
        .await
        .expect("ended");
    // The server may say so once, as an ordinary error, before the connection is gone.
    for _ in 0..2 {
        tx.fetch_one::<(i64,)>(&id).await.expect_err("ended");
    }
    drop(tx);
    let report = client.get(corlith_kernel::HEALTH_PATH).await;
    assert_eq!(report.status, StatusCode::OK, "the check does not fail");
    assert_eq!(
        report.text(),
        "ok\ndatabase: 1 connection(s) closed under an unfinished statement since the start"
    );
}

#[corlith_db::test]
async fn serve_stops_gracefully_when_asked(db: Db) {
    let app = AppBuilder::testing(db).build().await.expect("builds");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(app.serve_with_shutdown(listener, async move {
        let _ = stopped.await;
    }));
    stop.send(()).expect("server is waiting");
    let result = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("stops promptly")
        .expect("task");
    assert!(result.is_ok(), "{result:?}");
}

#[corlith_db::test]
async fn serve_answers_over_tcp(db: Db) {
    let app = AppBuilder::testing(db).build().await.expect("builds");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    let server = tokio::spawn(app.serve(listener));
    let mut stream = tokio::net::TcpStream::connect(address)
        .await
        .expect("connect");
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    stream
        .write_all(b"GET /nope HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .expect("write");
    let mut response = String::new();
    stream.read_to_string(&mut response).await.expect("read");
    assert!(response.starts_with("HTTP/1.1 404"), "{response}");
    server.abort();
}

/// The assistant's provider comes from `ai.provider`, not always Anthropic.
#[test]
fn the_assistant_provider_follows_the_settings() {
    let mut settings = corlith_core::Settings::default();
    assert!(
        corlith_kernel::assistant_from_settings(&settings)
            .expect("unconfigured is fine")
            .is_none()
    );
    settings.ai.provider = corlith_core::settings::AiProvider::OpenaiCompatible;
    settings.ai.base_url = Some("https://models.example.com/v1".to_owned());
    settings.ai.model = Some("local-model".to_owned());
    assert!(
        corlith_kernel::assistant_from_settings(&settings)
            .expect("builds")
            .is_some()
    );
}
