//! The kernel's side of plugin isolation: every hook the kernel or the admin fires is
//! classified for plugins, a plugin's hooks are never absent while plugins reload, and the
//! host holds each plugin to its key/value quota.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use corlith_core::Identifier;
use corlith_db::Db;
use corlith_entity::KvLimits;
use corlith_kernel::{App, AppBuilder};
use corlith_plugin::hook_policy::{Classification, Data};
use corlith_plugin::testing::{example_guest, examples_dir};
use corlith_plugin::{Capability, Package};
use serde_json::json;

fn hello() -> Vec<u8> {
    let manifest = std::fs::read(examples_dir().join("hello/plugin.toml")).expect("manifest");
    let component = example_guest("hello").unwrap_or_else(|error| panic!("{error}"));
    Package::new(manifest, component)
        .expect("package")
        .to_archive()
        .expect("archive")
}

fn id(name: &str) -> Identifier {
    Identifier::new(name).expect("id")
}

async fn app_with(db: Db, configure: impl FnOnce(AppBuilder) -> AppBuilder) -> App {
    configure(AppBuilder::testing(db).settings(|settings| settings.plugins.allow_unsigned = true))
        .build()
        .await
        .expect("builds")
}

/// Install and enable `hello` with what it requests, bound to the reviewed manifest.
async fn enable_hello(app: &App) {
    let ctx = app.context();
    corlith_kernel::governance::plugins::install(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        &hello(),
    )
    .await
    .expect("installed");
    let review = ctx.plugins.review(&id("hello")).await.expect("review");
    let granted: std::collections::BTreeSet<Capability> = ["log", "kv"]
        .iter()
        .map(|c| c.parse().expect("capability"))
        .collect();
    corlith_kernel::governance::plugins::enable(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &id("hello"),
        granted,
        &review.consent_sha256,
        &[],
    )
    .await
    .expect("enabled");
}

/// `HOOK_*` string constants (hook names; `HOOK_*_PROVIDER` names who registers, not a
/// hook) declared in the Rust sources under `dir`.
fn hook_constants(dir: &std::path::Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).expect("source dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            found.extend(hook_constants(&path));
            continue;
        }
        if path.extension().is_none_or(|ext| ext != "rs") {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("source");
        for line in source.lines() {
            let line = line.trim();
            if !(line.contains("const HOOK_") && line.contains(": &str = \""))
                || line.contains("_PROVIDER:")
            {
                continue;
            }
            let value = line
                .split_once(": &str = \"")
                .and_then(|(_, rest)| rest.split_once('"'))
                .map(|(value, _)| value.to_owned())
                .expect("a string constant");
            found.push(value);
        }
    }
    found
}

#[corlith_db::test]
async fn every_hook_the_kernel_or_admin_fires_is_classified(db: Db) {
    let app = app_with(db, |builder| builder).await;
    let policy = app.context().plugins.hook_policy();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut hooks = hook_constants(&root.join("src"));
    hooks.extend(hook_constants(&root.join("../corlith-admin/src")));
    assert!(hooks.contains(&"page.props".to_owned()), "{hooks:?}");
    assert!(
        hooks.iter().any(|hook| hook.starts_with("entity.")),
        "{hooks:?}"
    );
    let probe = id("probe");
    for hook in &hooks {
        match hook.split('.').collect::<Vec<_>>().as_slice() {
            // Entity events fire typed (`entity.<type>.<event>`,
            // `entity.<type>.<subtype>.<event>`); the broad name is never delivered.
            ["entity", event] => {
                for typed in [
                    format!("entity.content.{event}"),
                    format!("entity.content.article.{event}"),
                ] {
                    match policy.classify(&probe, &typed) {
                        Classification::Class(class) => assert_eq!(
                            class.data,
                            Data::Entity(id("content")),
                            "{typed} carries content"
                        ),
                        other => panic!("{typed} is not classified: {other:?}"),
                    }
                }
                assert!(
                    matches!(policy.classify(&probe, hook), Classification::Refused(_)),
                    "the broad {hook} is refused"
                );
            }
            _ => assert!(
                matches!(policy.classify(&probe, hook), Classification::Class(_)),
                "{hook} is not classified"
            ),
        }
    }
    // Module namespaces are reserved: a plugin named like a module gets no own hooks.
    for module in ["system", "admin", "auth", "entity", "kernel", "corlith"] {
        assert!(
            !matches!(
                policy.classify(&id(module), &format!("{module}.anything")),
                Classification::Class(_)
            ),
            "`{module}.*` is reserved"
        );
    }
    // A plugin's own namespace stays its own.
    assert!(matches!(
        policy.classify(&probe, "probe.greeting"),
        Classification::Class(_)
    ));
}

#[corlith_db::test]
async fn plugin_hooks_are_never_absent_during_a_reload(db: Db) {
    let app = app_with(db.clone(), |builder| builder).await;
    enable_hello(&app).await;
    let ctx = app.context();
    let hooks = Arc::clone(&ctx.hooks);
    assert_eq!(hooks.providers("page.props"), ["plugin:hello"]);

    // A reader on another OS thread checks continuously while plugins reload.
    let stop = Arc::new(AtomicBool::new(false));
    let checks = Arc::new(AtomicU64::new(0));
    let absent = Arc::new(AtomicU64::new(0));
    let reader = {
        let (stop, checks, absent, hooks) = (
            Arc::clone(&stop),
            Arc::clone(&checks),
            Arc::clone(&absent),
            Arc::clone(&hooks),
        );
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                if !hooks
                    .providers("page.props")
                    .contains(&"plugin:hello".to_owned())
                {
                    absent.fetch_add(1, Ordering::Relaxed);
                }
                checks.fetch_add(1, Ordering::Relaxed);
            }
        })
    };
    for _ in 0..15 {
        // Another process changed plugin state: this one reloads its manager.
        db.execute(
            &corlith_db::sea_query::Query::update()
                .table("plugin_state")
                .value(
                    "revision",
                    corlith_db::sea_query::ExprTrait::add(
                        corlith_db::sea_query::Expr::col("revision"),
                        1,
                    ),
                )
                .to_owned(),
        )
        .await
        .expect("bump");
        assert!(ctx.plugins.refresh().await.expect("refresh"), "reloaded");
        // Requests run against the reloaded hooks in the meantime.
        let props = ctx.hooks.filter("page.props", json!({})).await;
        assert_eq!(props["hello"], json!("Hello, world!"));
    }
    stop.store(true, Ordering::Relaxed);
    reader.join().expect("reader");
    assert!(checks.load(Ordering::Relaxed) > 0);
    assert_eq!(
        absent.load(Ordering::Relaxed),
        0,
        "the plugin's hook was missing during a reload"
    );
    // Exactly one registration is left: the old ones were removed.
    assert_eq!(hooks.providers("page.props"), ["plugin:hello"]);

    // Stopped elsewhere: the reload removes its hooks and permissions.
    let elsewhere = app_with(db, |builder| builder.plugin_watch(None)).await;
    corlith_kernel::governance::plugins::disable(
        elsewhere.context(),
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &id("hello"),
        None,
    )
    .await
    .expect("disabled elsewhere");
    assert!(ctx.plugins.refresh().await.expect("refresh"));
    assert!(hooks.providers("page.props").is_empty());
    assert!(
        !ctx.permissions
            .all()
            .iter()
            .any(|permission| permission.provider == "plugin:hello")
    );
}

#[corlith_db::test]
async fn a_plugin_over_its_key_value_quota_is_refused(db: Db) {
    let limits = KvLimits {
        max_keys: 1,
        ..corlith_kernel::host::PLUGIN_KV_LIMITS
    };
    let app = app_with(db, |builder| builder.plugin_kv_limits(limits)).await;
    enable_hello(&app).await;
    let ctx = app.context();
    assert_eq!(ctx.plugins.kv_limits(), limits);
    let hello = id("hello");
    let request = |path: &str| corlith_plugin::PluginRequest {
        method: "POST".into(),
        path: path.into(),
        headers: vec![(
            "content-type".into(),
            "application/x-www-form-urlencoded".into(),
        )],
        body: b"name=Ada".to_vec(),
        principal: corlith_plugin::PluginPrincipal {
            user_id: Some("u".into()),
            permissions: ["plugin.hello.greet".to_owned()].into(),
        },
        ..corlith_plugin::PluginRequest::default()
    };
    // The first key fits the quota.
    ctx.plugins
        .handle_request(&hello, request("greet"))
        .await
        .expect("first key stored");
    let namespace = ctx
        .kv
        .namespace(corlith_kernel::host::kv_namespace(&hello).expect("namespace"));
    assert_eq!(namespace.usage().await.expect("usage").keys, 1);
    // Viewing the page stores a second key (`visits`): refused, nothing written.
    let mut view = request("");
    view.method = "GET".into();
    view.body = Vec::new();
    view.principal.permissions = ["plugin.hello.view".to_owned()].into();
    let refused = ctx.plugins.handle_request(&hello, view).await;
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(namespace.usage().await.expect("usage").keys, 1);
    assert_eq!(namespace.get("visits").await.expect("get"), None);
}

/// Dropping an application releases its services. Kernel and plugin hook handlers used to
/// hold the services that own the hook bus they are registered on, so every dropped app
/// (its database db included) stayed alive forever; under `#[corlith_db::test]` the leaked
/// pools kept their connection permits and later tests timed out waiting for one.
#[corlith_db::test]
async fn a_dropped_app_releases_its_hook_bus_and_kernel_handlers_fail_closed(db: Db) {
    let app = app_with(db, |builder| builder).await;
    enable_hello(&app).await;
    let hooks = Arc::clone(&app.context().hooks);
    assert!(!hooks.providers("page.props").is_empty(), "hello is hooked");
    drop(app);
    // Enabling the plugin was a change through the gate: what follows it for the addresses is
    // carried out just after it, holding the application while that work runs (twenty-fourth
    // review Q1). Released once it is done (five seconds at most).
    for _ in 0..100 {
        if Arc::strong_count(&hooks) == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(
        Arc::strong_count(&hooks),
        1,
        "nothing but this test holds the bus once the app is gone"
    );
    assert!(
        hooks.providers("page.props").is_empty(),
        "plugin hooks are removed"
    );
    // The kernel's own handlers outlive nothing they check: run now, they refuse.
    let delete = json!({
        "id": "00000000-0000-0000-0000-000000000001",
        "context": { "user_id": null, "permissions": [] },
    });
    let refused = hooks
        .try_filter(corlith_entity::EntityHook::BeforeDelete.name(), delete)
        .await
        .expect_err("a delete is refused once entity access is gone");
    assert!(
        refused.to_string().contains("no longer available"),
        "{refused}"
    );
    let restricted = hooks
        .try_filter(
            corlith_entity::EntityHook::RestrictQuery.name(),
            json!({ "context": {} }),
        )
        .await;
    assert!(restricted.is_err(), "{restricted:?}");
}

/// Third review, closed hook bus: once the application is dropped, access decisions that
/// would consult the (now gone) access hooks deny, rather than reading "no handler" as
/// "nothing objects"; listings and the entity service's hook shortcuts fail too.
#[corlith_db::test]
async fn a_closed_bus_denies_access_decisions(db: Db) {
    let app = app_with(db, |builder| builder).await;
    let ctx = app.context();
    let access = ctx.entity_access.clone();
    let hooks = Arc::clone(&ctx.hooks);
    let content = corlith_core::Identifier::new("content").expect("name");
    let article = corlith_core::Identifier::new("article").expect("name");
    let editor = corlith_auth::Principal {
        user: Some(corlith_auth::UserSummary {
            id: uuid::Uuid::now_v7(),
            username: "editor".into(),
            email: "editor@example.com".into(),
        }),
        roles: ["authenticated".to_owned()].into(),
        permissions: ["content.article.create".to_owned()].into(),
        is_admin: false,
    };
    let target = corlith_kernel::Target::new_entity(&content, &article);
    assert!(
        access
            .allows(&editor, corlith_kernel::Operation::Create, &target)
            .await
            .expect("decided"),
        "allowed while the application runs"
    );
    drop(app);
    assert!(hooks.is_closed());
    assert!(
        !access
            .allows(&editor, corlith_kernel::Operation::Create, &target)
            .await
            .unwrap_or(false),
        "a closed bus denies"
    );
    assert!(hooks.idle(["entity.access"]).is_err());
}

/// Second review C1 residual: the kernel's access hook payload names the operation and
/// the entity, never the visitor's account or roles.
#[corlith_db::test]
async fn access_hooks_are_not_told_who_is_asking(db: Db) {
    let app = app_with(db, |builder| builder).await;
    let ctx = app.context();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let record = Arc::clone(&seen);
    ctx.hooks.register(
        corlith_kernel::HOOK_ENTITY_ACCESS,
        "probe",
        0,
        corlith_core::hooks::handler_fn(move |payload: serde_json::Value| {
            let record = Arc::clone(&record);
            async move {
                record.lock().expect("lock").push(payload.clone());
                Ok(payload)
            }
        }),
    );
    let content = Identifier::new("content").expect("name");
    let article = Identifier::new("article").expect("name");
    let editor = corlith_auth::Principal {
        user: Some(corlith_auth::UserSummary {
            id: uuid::Uuid::now_v7(),
            username: "editor".into(),
            email: "editor@example.com".into(),
        }),
        roles: ["authenticated".to_owned(), "editor".to_owned()].into(),
        permissions: ["content.article.create".to_owned()].into(),
        is_admin: false,
    };
    assert!(
        ctx.entity_access
            .allows(
                &editor,
                corlith_kernel::Operation::Create,
                &corlith_kernel::Target::new_entity(&content, &article),
            )
            .await
            .expect("decided")
    );
    let payloads = seen.lock().expect("lock").clone();
    assert_eq!(payloads.len(), 1);
    assert!(payloads[0].get("account").is_none(), "{}", payloads[0]);
    assert!(payloads[0].get("roles").is_none(), "{}", payloads[0]);
    assert_eq!(payloads[0]["operation"], json!("create"));
    assert_eq!(payloads[0]["principal_class"], json!("authenticated"));
}
