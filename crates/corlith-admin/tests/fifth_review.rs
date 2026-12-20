//! Fifth review, admin side: exploit tests written before the fixes (each names the finding
//! it proves).
//!
//! * **V3** — removing a security-critical plugin's restrictions (disable, uninstall, its
//!   settings) needs full administrator authority and the password, as adding them does.
//! * **V2** — a subtype rename (or delete) is refused while a plugin subscribes to hooks
//!   scoped to that subtype.
//! * **V8** — an out-of-range `?offset=` never becomes a cache key.
//! * **V11** — a job or cache action is audited before it runs, and its result after.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::{Error, Identifier};
use corlith_db::Db;
use corlith_db::sea_query::{Asterisk, Expr, ExprTrait, Func, Query};
use corlith_http::testing::TestClient;
use corlith_kernel::governance::{self, Actor, AuditQuery, audit_log};
use corlith_kernel::jobs::{Job, JobContext, JobError, NewJob, Producer};
use corlith_kernel::{App, AppBuilder, AppContext, Module, Registrar};
use corlith_plugin::testing::example_guest;
use corlith_plugin::{Capability, Package, generate_keypair};
use ed25519_dalek::SigningKey;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

const GRANT: [&str; 4] = [
    "kv",
    "config:read",
    "entity:read:content",
    "entity:write:content",
];

fn guard() -> Identifier {
    name("guard")
}

/// A restriction plugin (the `hostile` guest's spy) subscribed to `hook`, signed.
fn guard_package(key: &SigningKey, hook: &str) -> Vec<u8> {
    let manifest = format!(
        "id = \"guard\"\nname = \"Guard\"\nversion = \"1.0.0\"\napi_version = \"0.2\"\n\
         capabilities = [{}]\n\n[[hooks]]\nname = \"{hook}\"\n\n\
         [config.deny_access]\ntype = \"boolean\"\ntitle = \"Deny every access\"\n",
        GRANT.map(|c| format!("\"{c}\"")).join(", ")
    );
    let component = example_guest("hostile").unwrap_or_else(|error| panic!("{error}"));
    let mut package = Package::new(manifest.into_bytes(), component).expect("package");
    package.sign(key);
    package.to_archive().expect("archive")
}

/// A site with the `guard` plugin (hooked to `hook`) installed and enabled by the operator.
async fn site(db: Db, hook: &str) -> App {
    let (key, public) = generate_keypair();
    let app = app_with(db, move |builder| {
        builder.settings(|s| s.plugins.trusted_keys = vec![public])
    })
    .await;
    let ctx = app.context();
    governance::plugins::install(ctx, &Actor::testing_operator(), &guard_package(&key, hook))
        .await
        .expect("installed");
    let review = ctx.plugins.review(&guard()).await.expect("review");
    let granted: BTreeSet<Capability> = GRANT
        .iter()
        .map(|c| c.parse().expect("capability"))
        .collect();
    governance::plugins::enable(
        ctx,
        &Actor::testing_operator(),
        None,
        &guard(),
        granted,
        &review.consent_sha256,
        &[],
    )
    .await
    .expect("enabled");
    app
}

fn confirmation(info: &Value, password: Option<&str>) -> Value {
    let mut body = json!({
        "confirm_version": info["removal_version"],
        "confirm_consent_sha256": info["removal_consent_sha256"],
        "confirm_restrictions": info["removal"],
    });
    if let Some(password) = password {
        body["password"] = json!(password);
    }
    body
}

async fn guard_info(client: &mut TestClient) -> Value {
    let listed = page(client, "/admin/plugins", "Admin/Plugins/Index").await;
    listed.props["plugins"]
        .as_array()
        .expect("plugins")
        .iter()
        .find(|plugin| plugin["id"] == json!("guard"))
        .cloned()
        .expect("guard listed")
}

async fn guard_active(ctx: &AppContext) -> bool {
    ctx.plugins
        .list()
        .await
        .expect("list")
        .iter()
        .any(|plugin| plugin.id == guard() && plugin.active)
}

/// A user holding only `plugin.administer` (and the admin area), signed in.
async fn limited_plugin_administrator(app: &App) -> TestClient {
    let ctx = app.context();
    role(ctx, "plugins", &["admin.access", "plugin.administer"]).await;
    user(ctx, "pat", &["plugins"]).await;
    login(app, "pat").await
}

// ---------------------------------------------------------------------------------------
// V3

#[corlith_db::test]
async fn v3_a_limited_actor_cannot_remove_a_security_critical_plugins_restrictions(db: Db) {
    let app = site(db, "entity.content.access").await;
    let ctx = app.context();
    admin(ctx).await;
    let mut pat = limited_plugin_administrator(&app).await;
    let mut root = login(&app, "root").await;
    let info = guard_info(&mut root).await;
    assert!(
        info["removal"]
            .as_array()
            .is_some_and(|items| !items.is_empty()),
        "{info}"
    );

    // Disable and uninstall, with a correct confirmation and the right password.
    for (method, path) in [
        (Method::POST, "/admin/plugins/guard/disable"),
        (Method::DELETE, "/admin/plugins/guard"),
    ] {
        let response = send(
            &mut pat,
            method.clone(),
            path,
            confirmation(&info, Some(PASSWORD)),
            "/admin/plugins",
        )
        .await;
        assert_eq!(
            response.status,
            StatusCode::FORBIDDEN,
            "V3: a limited plugin administrator removed a security-critical plugin ({method} {path}): {}",
            response.text()
        );
        assert!(guard_active(ctx).await, "{method} {path}: removed");
    }
    // Its settings too: they can switch the restriction off.
    let response = send(
        &mut pat,
        Method::PUT,
        "/admin/plugins/guard/settings",
        json!({ "settings": { "deny_access": false }, "password": PASSWORD }),
        "/admin/plugins",
    )
    .await;
    assert_eq!(
        response.status,
        StatusCode::FORBIDDEN,
        "V3: a limited plugin administrator saved a security-critical plugin's settings: {}",
        response.text()
    );
}

#[corlith_db::test]
async fn v3_an_administrator_needs_the_password_to_remove_a_security_critical_plugin(db: Db) {
    let app = site(db, "entity.content.access").await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let info = guard_info(&mut root).await;

    for password in [None, Some("not the password at all")] {
        let response = send(
            &mut root,
            Method::POST,
            "/admin/plugins/guard/disable",
            confirmation(&info, password),
            "/admin/plugins",
        )
        .await;
        assert_eq!(
            response.status.as_u16(),
            303,
            "V3: disabling a security-critical plugin without the right password ({password:?}) was not refused"
        );
        let errors = errors_after(&mut root, &response, "/admin/plugins").await;
        assert!(errors["password"].is_string(), "{errors}");
        assert!(guard_active(ctx).await, "{password:?}: removed");
    }
    let response = send(
        &mut root,
        Method::POST,
        "/admin/plugins/guard/disable",
        confirmation(&info, Some(PASSWORD)),
        "/admin/plugins",
    )
    .await;
    assert_redirect(&response, 302, "/admin/plugins");
    assert!(!guard_active(ctx).await);
    let audit = audit_log(
        ctx,
        &AuditQuery {
            action: Some("plugin.disable".to_owned()),
            limit: 10,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log");
    assert_eq!(audit.entries.len(), 1, "audited once");
}

// ---------------------------------------------------------------------------------------
// V2

#[corlith_db::test]
async fn v2_a_subtype_a_plugin_restricts_cannot_be_renamed_or_deleted(db: Db) {
    let app = site(db, "entity.content.article.access").await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "structure", &["admin.access", "structure.administer"]).await;
    let sam = user(ctx, "sam", &["structure"]).await;
    let story = article(ctx, "Secret story", true, None).await;
    let path = format!("/content/{}", story.id);
    governance::plugins::save_settings(
        ctx,
        &Actor::testing_operator(),
        None,
        &guard(),
        &BTreeMap::from([("deny_access".to_owned(), json!(true))]),
    )
    .await
    .expect("the plugin denies");
    assert_eq!(status(&app, &path).await, 404, "restricted");

    let renamed = corlith_kernel::subtype_rename::rename_subtype(
        ctx,
        &Actor::unattended(sam.id),
        &name("content"),
        &name("article"),
        name("article2"),
    )
    .await;
    match &renamed {
        Err(Error::Conflict(message)) => {
            assert!(message.contains("guard"), "names the plugin: {message}");
        }
        other => panic!(
            "V2: renaming a subtype a plugin restricts was not refused with a conflict: {other:?}"
        ),
    }
    assert_eq!(
        status(&app, &path).await,
        404,
        "V2: the restricted entity became visible"
    );

    let deleted = ctx
        .entity_access
        .delete_subtype(
            &Actor::unattended(sam.id),
            &name("content"),
            &name("article"),
        )
        .await;
    assert!(
        matches!(&deleted, Err(Error::Conflict(message)) if message.contains("guard")),
        "V2: deleting a subtype a plugin restricts was not refused: {deleted:?}"
    );
    // A subtype no plugin names is renamed as before.
    let page_subtype = corlith_kernel::subtype_rename::rename_subtype(
        ctx,
        &Actor::unattended(sam.id),
        &name("content"),
        &name("page"),
        name("sheet"),
    )
    .await;
    assert!(page_subtype.is_ok(), "{page_subtype:?}");
}

// ---------------------------------------------------------------------------------------
// V8

fn titles(page: &corlith_http::inertia::Page) -> Vec<String> {
    page.props["items"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["title"].as_str().expect("title").to_owned())
        .collect()
}

async fn cached_pages(ctx: &AppContext) -> i64 {
    let (count,): (i64,) = ctx
        .db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col(Asterisk)))
                .from("cache_entries")
                .and_where(Expr::col("bin").eq("pages"))
                .to_owned(),
        )
        .await
        .expect("count");
    count
}

#[corlith_db::test]
async fn v8_an_out_of_range_offset_never_becomes_a_cache_key(db: Db) {
    let app = app_with(db, |builder| {
        builder
            .settings(|s| s.cache.backend = corlith_core::settings::CacheBackendSetting::Database)
    })
    .await;
    let ctx = app.context();
    for n in 0..25 {
        article(ctx, &format!("Story {n:02}"), true, None).await;
    }
    let mut anonymous = visitor(&app).await;
    let last = page(&mut anonymous, "/?offset=20", "Site/Home").await;
    assert_eq!(titles(&last).len(), 5);
    let before = cached_pages(ctx).await;
    for n in 0..50_u64 {
        let beyond = page(
            &mut anonymous,
            &format!("/?offset={}", 1_000 + n * 7_919),
            "Site/Home",
        )
        .await;
        assert_eq!(
            titles(&beyond),
            titles(&last),
            "V8: an out-of-range offset is answered differently from the last page"
        );
    }
    let after = cached_pages(ctx).await;
    assert!(
        after <= before,
        "V8: out-of-range offsets became cache keys ({before} entries before, {after} after)"
    );
    // The largest offset a request can carry is no key either, nor is garbage.
    for query in ["offset=18446744073709551615", "offset=-1", "offset=x"] {
        page(&mut anonymous, &format!("/?{query}"), "Site/Home").await;
    }
    assert!(cached_pages(ctx).await <= before + 1);
}

// ---------------------------------------------------------------------------------------
// V11

const SECRET: &str = "s3cr3t-token-do-not-show";

#[derive(Debug, Serialize, Deserialize)]
struct Deliver {
    to: String,
    token: String,
}

impl Job for Deliver {
    const TYPE: &'static str = "ops.deliver";
    const QUEUE: &'static str = "mail";
    fn summary(&self) -> Value {
        json!({ "to": "a***@example.com" })
    }
}

#[derive(Clone, Default)]
struct Ops {
    producer: std::sync::Arc<std::sync::OnceLock<Producer>>,
}

impl Module for Ops {
    fn job_producer(&self, producer: Producer) {
        self.producer.set(producer).expect("handed over once");
    }

    fn name(&self) -> &'static str {
        "ops"
    }

    fn version(&self) -> &'static str {
        "1.0.0"
    }

    fn register(&self, registrar: &mut Registrar) {
        registrar.job::<Deliver, _, _>(|_job, _context: JobContext, _app| async move {
            Ok::<_, JobError>(())
        });
    }
}

async fn deliver(ops: &Ops, ctx: &AppContext) -> Uuid {
    let producer = ops.producer.get().expect("handed a producer");
    ctx.jobs
        .jobs()
        .enqueue(
            NewJob::new(
                producer,
                &Deliver {
                    to: "alice@example.com".into(),
                    token: SECRET.into(),
                },
            )
            .expect("job"),
        )
        .await
        .expect("enqueued")
        .id
}

/// V11 exploit: the actor loses `jobs.administer` while the operation runs (the job's
/// `job.cancelled` hook is where it happens here). The operation is done; its audit record
/// must exist regardless. Today the record is written after the operation and refused.
#[corlith_db::test]
async fn v11_a_job_action_is_audited_before_it_runs(db: Db) {
    let ops = Ops::default();
    let app = AppBuilder::testing(db)
        .module(corlith_admin::AdminModule)
        .module(ops.clone())
        .build()
        .await
        .expect("app builds");
    let ctx = app.context().clone();
    role(&ctx, "ops", &["admin.access", "jobs.administer"]).await;
    user(&ctx, "olga", &["ops"]).await;
    let id = deliver(&ops, &ctx).await;
    let revoker = ctx.clone();
    ctx.hooks.register(
        "job.cancelled",
        "revoker",
        0,
        corlith_core::handler_fn(move |payload| {
            let ctx = revoker.clone();
            async move {
                governance::save_grants(
                    &ctx,
                    &Actor::testing_operator(),
                    BTreeMap::from([("ops".to_owned(), vec!["admin.access".to_owned()])]),
                    false,
                    &[],
                )
                .await?;
                Ok(payload)
            }
        }),
    );
    let mut olga = login(&app, "olga").await;
    let response = send(
        &mut olga,
        Method::POST,
        &format!("/admin/jobs/{id}/cancel"),
        json!({}),
        "/admin/jobs",
    )
    .await;
    let _ = response;
    let job = ctx.jobs.jobs().get(id).await.expect("job").expect("exists");
    assert_eq!(
        job.state.as_str(),
        "cancelled",
        "the operation ran (its hook revoked the permission during it)"
    );
    let entries = audit_log(
        &ctx,
        &AuditQuery {
            action: Some("job.cancel".to_owned()),
            limit: 10,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries;
    assert!(
        !entries.is_empty(),
        "V11: a job was cancelled and no audit record of the action exists"
    );
    assert!(
        entries
            .iter()
            .all(|entry| !entry.summary.to_string().contains(SECRET)),
        "no payload in the log"
    );
}

async fn status(app: &App, path: &str) -> u16 {
    visitor(app).await.inertia_get(path).await.status.as_u16()
}

// ---------------------------------------------------------------------------------------
// V4 (admin side): the page reports whether the publisher ledger is authenticated.

#[corlith_db::test]
async fn v4_the_plugins_page_reports_an_authenticated_ledger(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|s| {
            s.plugins.ledger_key = Some(corlith_core::settings::SecretText::new("0a".repeat(32)));
        })
    })
    .await;
    admin(app.context()).await;
    let mut root = login(&app, "root").await;
    let listed = page(&mut root, "/admin/plugins", "Admin/Plugins/Index").await;
    assert_eq!(listed.props["ledger_authenticated"], json!(true));
}
