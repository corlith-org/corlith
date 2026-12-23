//! Sixth review, kernel side: exploit tests written before the fixes (each names the finding
//! it proves).
//!
//! * **W10** — production does not run installed plugins without a ledger key unless the
//!   operator says so explicitly.

use corlith_core::Environment;
use corlith_core::settings::SecretText;
use corlith_db::Db;
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::{App, AppBuilder};
use corlith_plugin::Package;
use corlith_plugin::testing::example_guest;

const LEDGER_KEY_HEX: &str = "0707070707070707070707070707070707070707070707070707070707070707";

fn tenancy_package(key: &ed25519_dalek::SigningKey) -> Vec<u8> {
    let manifest = "id = \"tenancy\"\nname = \"tenancy\"\nversion = \"1.0.0\"\napi_version = \"0.3\"\n\
         capabilities = [\"entity:read:content\", \"entity:write:content\"]\n\n\
         [[hooks]]\nname = \"entity.content.access\"\n";
    let component = example_guest("hostile").unwrap_or_else(|error| panic!("{error}"));
    let mut package = Package::new(manifest.as_bytes().to_vec(), component).expect("package");
    package.sign(key);
    package.to_archive().expect("archive")
}

struct Mode {
    production: bool,
    key: Option<&'static str>,
    allow: bool,
}

const DEVELOPMENT: Mode = Mode {
    production: false,
    key: None,
    allow: false,
};
const PRODUCTION: Mode = Mode {
    production: true,
    key: None,
    allow: false,
};

async fn start(
    db: &Db,
    dir: &std::path::Path,
    trusted: &str,
    mode: &Mode,
) -> corlith_core::Result<App> {
    let trusted = trusted.to_owned();
    let (production, key, allow) = (mode.production, mode.key, mode.allow);
    AppBuilder::testing(db.clone())
        .plugins_dir(dir)
        .settings(move |settings| {
            settings.plugins.trusted_keys = vec![trusted];
            settings.plugins.ledger_key = key.map(SecretText::new);
            settings.plugins.allow_unauthenticated_ledger = allow;
            if production {
                settings.app.environment = Environment::Production;
                settings.app.base_url = "https://site.example".to_owned();
                settings.http.bind = "0.0.0.0:8080".to_owned();
                settings.http.behind_proxy = Some(false);
            }
        })
        .build()
        .await
}

async fn install_tenancy(app: &App, key: &ed25519_dalek::SigningKey) -> corlith_core::Result<()> {
    governance::plugins::install(
        app.context(),
        &Actor::testing_operator(),
        &tenancy_package(key),
    )
    .await
    .map(drop)
}

fn refused_with_the_command(error: &corlith_core::Error) -> bool {
    let message = error.to_string();
    message.contains("plugins.ledger_key") && message.contains("corlith plugin ledger-key generate")
}

// ---------------------------------------------------------------------------------------
// W10

#[corlith_db::test]
async fn w10_production_without_a_ledger_key_refuses_to_start_with_a_plugin_installed(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (key, public) = corlith_plugin::generate_keypair();
    let first = start(&db, dir.path(), &public, &DEVELOPMENT)
        .await
        .expect("development starts");
    install_tenancy(&first, &key).await.expect("installed");
    drop(first);

    // Development and test are unchanged.
    let again = start(&db, dir.path(), &public, &DEVELOPMENT).await;
    assert!(again.is_ok(), "development starts: {:?}", again.err());
    drop(again);

    let refused = start(&db, dir.path(), &public, &PRODUCTION).await;
    match refused {
        Err(error) => assert!(refused_with_the_command(&error), "{error}"),
        Ok(_) => {
            panic!("W10: production started with a plugin installed and no plugins.ledger_key")
        }
    }

    // With a key it starts (adopting the ledger).
    let keyed = Mode {
        key: Some(LEDGER_KEY_HEX),
        ..PRODUCTION
    };
    let started = start(&db, dir.path(), &public, &keyed).await;
    assert!(started.is_ok(), "{:?}", started.err());
    drop(started);
}

#[corlith_db::test]
async fn w10_the_explicit_unsafe_setting_starts_with_a_warning_and_an_audit_record(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (key, public) = corlith_plugin::generate_keypair();
    let first = start(&db, dir.path(), &public, &DEVELOPMENT)
        .await
        .expect("development starts");
    install_tenancy(&first, &key).await.expect("installed");
    drop(first);

    let allowed = Mode {
        allow: true,
        ..PRODUCTION
    };
    let app = start(&db, dir.path(), &public, &allowed)
        .await
        .expect("W10: the explicit setting did not allow starting");
    let log = governance::audit_log(
        app.context(),
        &governance::AuditQuery {
            action: Some("plugin.ledger_unauthenticated".to_owned()),
            limit: 10,
            ..governance::AuditQuery::default()
        },
    )
    .await
    .expect("log");
    assert_eq!(log.entries.len(), 1, "one audit record for the start");
    assert_eq!(log.entries[0].actor_kind, "system");
}

#[corlith_db::test]
async fn w10_without_plugins_production_starts_and_the_first_install_is_refused(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (key, public) = corlith_plugin::generate_keypair();
    let app = start(&db, dir.path(), &public, &PRODUCTION)
        .await
        .expect("no plugins installed: it starts");
    let refused = install_tenancy(&app, &key).await;
    match refused {
        Err(error) => assert!(refused_with_the_command(&error), "{error}"),
        Ok(()) => panic!("W10: the first plugin was installed in production without a key"),
    }
    assert!(!app.context().plugins.any_installed());
    drop(app);

    // With the explicit setting it installs.
    let allowed = Mode {
        allow: true,
        ..PRODUCTION
    };
    let app = start(&db, dir.path(), &public, &allowed)
        .await
        .expect("starts");
    install_tenancy(&app, &key).await.expect("installed");
    assert!(app.context().plugins.any_installed());
    drop(app);
}

// ---------------------------------------------------------------------------------------
// W8

/// A native module with a chosen name that registers nothing.
struct Named(&'static str);

impl corlith_kernel::Module for Named {
    fn name(&self) -> &'static str {
        self.0
    }

    fn version(&self) -> &'static str {
        "1"
    }
}

#[corlith_db::test]
async fn w8_a_module_named_like_a_kernel_provider_is_a_build_error(db: Db) {
    // Every name the page-cache rule or the producer hand-out trusts, and every module the
    // builder adds itself.
    for reserved in corlith_kernel::RESERVED_NAMES {
        let built = AppBuilder::testing(db.clone())
            .module(Named(reserved))
            .build()
            .await;
        match built {
            Err(error) => assert!(
                error.to_string().contains("reserved name"),
                "{reserved}: {error}"
            ),
            Ok(_) => panic!("W8: a module named `{reserved}` was accepted"),
        }
    }
    for trusted in corlith_kernel::TRUSTED_READ_PROVIDERS {
        assert!(
            corlith_kernel::is_reserved(trusted),
            "the page cache trusts `{trusted}`, which is not reserved"
        );
    }
    // Any other name builds.
    AppBuilder::testing(db)
        .module(Named("blog"))
        .build()
        .await
        .expect("an ordinary name builds");
}

// ---------------------------------------------------------------------------------------
// W6 (proxy detection)

async fn request_from(
    client: &mut corlith_http::testing::TestClient,
    peer: &str,
    forwarded: Option<(&str, &str)>,
) {
    let mut builder = corlith_http::testing::get("/");
    if let Some((header, value)) = forwarded {
        builder = builder.header(header, value);
    }
    let mut request = builder.body(axum::body::Body::empty()).expect("request");
    let peer: std::net::SocketAddr = peer.parse().expect("peer");
    request
        .extensions_mut()
        .insert(axum::extract::ConnectInfo(peer));
    client.send(request).await;
}

#[corlith_db::test]
async fn w6_an_unconfigured_proxy_is_a_visible_warning(db: Db) {
    let app = AppBuilder::testing(db.clone())
        .build()
        .await
        .expect("builds");
    let ctx = app.context().clone();
    let mut client = corlith_http::testing::TestClient::new(app.router());

    // Not through a proxy: a public peer (its header is never believed), a private peer
    // without the header.
    request_from(
        &mut client,
        "203.0.113.5:1000",
        Some(("x-forwarded-for", "198.51.100.1")),
    )
    .await;
    request_from(&mut client, "10.0.0.2:1000", None).await;
    assert!(ctx.warnings.list().is_empty(), "{:?}", ctx.warnings.list());
    assert_eq!(client.get(corlith_kernel::HEALTH_PATH).await.text(), "ok");

    // A private peer with the header, and no trusted proxy.
    request_from(
        &mut client,
        "10.0.0.2:1000",
        Some(("x-forwarded-for", "198.51.100.1")),
    )
    .await;
    let warnings = ctx.warnings.list();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("http.trusted_proxies"), "{warnings:?}");
    // Once per start, whatever the header or the peer.
    request_from(
        &mut client,
        "127.0.0.1:1000",
        Some(("forwarded", "for=198.51.100.2")),
    )
    .await;
    request_from(
        &mut client,
        "[fe80::1]:1000",
        Some(("x-forwarded-for", "198.51.100.3")),
    )
    .await;
    assert_eq!(ctx.warnings.list().len(), 1);
    let health = client.get(corlith_kernel::HEALTH_PATH).await;
    assert_eq!(
        health.status,
        axum::http::StatusCode::OK,
        "never fails the check"
    );
    assert!(
        health.text().starts_with("ok") && health.text().contains("\nwarning: requests arrive"),
        "{}",
        health.text()
    );
}

#[corlith_db::test]
async fn w6_a_configured_proxy_is_not_a_warning(db: Db) {
    let app = AppBuilder::testing(db)
        .settings(|settings| settings.http.trusted_proxies = vec!["10.0.0.0/16".to_owned()])
        .build()
        .await
        .expect("builds");
    let mut client = corlith_http::testing::TestClient::new(app.router());
    request_from(
        &mut client,
        "10.0.0.2:1000",
        Some(("x-forwarded-for", "198.51.100.1")),
    )
    .await;
    assert!(app.context().warnings.list().is_empty());
}

// ---------------------------------------------------------------------------------------
// W3 (kernel side)

const KEYED: Mode = Mode {
    production: false,
    key: Some(LEDGER_KEY_HEX),
    allow: false,
};

/// A chained pin for `tenancy` appended straight to the database, as whoever holds the
/// database credentials could.
async fn forge_pin(db: &Db, other_public: &str) -> String {
    let store = corlith_kernel::plugins::PluginStateTable::new(db.clone());
    let entries = corlith_plugin::PluginStateStore::ledger(&store)
        .await
        .expect("reads")
        .expect("a separate ledger");
    let tip = entries
        .last()
        .map(corlith_plugin::entry_hash)
        .expect("entries");
    let forged: corlith_plugin::LedgerEntry = serde_json::from_value(serde_json::json!({
        "kind": "pin", "id": "tenancy", "key": other_public, "version": "1.0.0",
        "reason": serde_json::to_value(corlith_plugin::PinReason::Approved).expect("reason"),
        "prev": tip, "seq": entries.len(),
    }))
    .expect("an entry");
    let hash = corlith_plugin::entry_hash(&forged);
    corlith_plugin::PluginStateStore::append_ledger(&store, &[forged])
        .await
        .expect("appended");
    hash
}

#[corlith_db::test]
async fn w3_surplus_ledger_entries_are_not_adopted_automatically(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (key, public) = corlith_plugin::generate_keypair();
    let (_, other_public) = corlith_plugin::generate_keypair();
    let unkeyed = start(&db, dir.path(), &public, &DEVELOPMENT)
        .await
        .expect("starts");
    install_tenancy(&unkeyed, &key).await.expect("installed");
    let id = corlith_core::Identifier::new("tenancy").expect("name");
    let review = unkeyed.context().plugins.review(&id).await.expect("review");
    governance::plugins::enable(
        unkeyed.context(),
        &Actor::testing_operator(),
        None,
        &id,
        ["entity:read:content", "entity:write:content"]
            .iter()
            .map(|c| c.parse().expect("capability"))
            .collect(),
        &review.consent_sha256,
        &review.removed_restrictions,
    )
    .await
    .expect("enabled");
    drop(unkeyed);
    // Between the last export of the head and the key being set, someone appends a pin.
    let forged = forge_pin(&db, &other_public).await;

    // The key is set: the start does not fail and does not adopt; the plugin is held.
    let app = start(&db, dir.path(), &public, &KEYED)
        .await
        .expect("W3: a surplus entry made the start fail");
    let ctx = app.context().clone();
    let audit = |action: &str| governance::AuditQuery {
        action: Some(action.to_owned()),
        limit: 10,
        ..governance::AuditQuery::default()
    };
    let adopted = governance::audit_log(&ctx, &audit("plugin.ledger_key.adopt"))
        .await
        .expect("log");
    assert!(
        adopted.entries.is_empty(),
        "W3: a ledger with a surplus entry was adopted automatically"
    );
    let listed = ctx.plugins.list().await.expect("list");
    assert!(
        listed
            .iter()
            .all(|plugin| !plugin.active && plugin.held.is_some()),
        "{listed:?}"
    );
    assert!(
        ctx.warnings
            .list()
            .iter()
            .any(|warning| warning.contains("ledger-adopt")),
        "{:?}",
        ctx.warnings.list()
    );

    // The operator is shown the entry and must decide on it.
    let surplus = governance::plugins::ledger_adoption_surplus(&ctx)
        .await
        .expect("surplus");
    assert_eq!(surplus.len(), 1, "{surplus:?}");
    assert_eq!(surplus[0].entry_sha256, forged);
    let silent = governance::plugins::adopt_ledger(
        &ctx,
        &Actor::testing_operator(),
        &corlith_plugin::AdoptionDecision::default(),
    )
    .await;
    assert!(
        matches!(silent, Err(corlith_core::Error::Conflict(_))),
        "no decision, no adoption: {silent:?}"
    );
    // A non-administrator cannot.
    let user = Actor::unattended(uuid::Uuid::new_v4());
    let refused = governance::plugins::adopt_ledger(
        &ctx,
        &user,
        &corlith_plugin::AdoptionDecision {
            accept: vec![],
            reject: vec![forged.clone()],
        },
    )
    .await;
    assert!(
        matches!(refused, Err(corlith_core::Error::AccessDenied(_))),
        "{refused:?}"
    );

    governance::plugins::adopt_ledger(
        &ctx,
        &Actor::testing_operator(),
        &corlith_plugin::AdoptionDecision {
            accept: vec![],
            reject: vec![forged.clone()],
        },
    )
    .await
    .expect("adopted with the entry rejected");
    let adopted = governance::audit_log(&ctx, &audit("plugin.ledger_key.adopt"))
        .await
        .expect("log");
    assert_eq!(adopted.entries.len(), 1);
    assert_eq!(
        adopted.entries[0].summary["rejected"],
        serde_json::json!([forged])
    );
    assert_eq!(adopted.entries[0].actor_kind, "operator");
    assert!(
        !ctx.warnings
            .list()
            .iter()
            .any(|w| w.contains("ledger-adopt"))
    );
    drop(app);

    // After a restart the ledger verifies and is authenticated. Nothing recorded the plugin as
    // suspended while the adoption waited (seventh review X13), so it runs again as it was;
    // reviewing and enabling it again still works.
    let again = start(&db, dir.path(), &public, &KEYED)
        .await
        .expect("starts");
    let ctx = again.context();
    assert!(ctx.plugins.manager().ledger_authenticated());
    assert!(
        governance::plugins::ledger_adoption_surplus(ctx)
            .await
            .expect("surplus")
            .is_empty()
    );
    let review = ctx.plugins.review(&id).await.expect("review");
    governance::plugins::enable(
        ctx,
        &Actor::testing_operator(),
        None,
        &id,
        ["entity:read:content", "entity:write:content"]
            .iter()
            .map(|c| c.parse().expect("capability"))
            .collect(),
        &review.consent_sha256,
        &review.removed_restrictions,
    )
    .await
    .expect("W3: the plugin cannot be reviewed and enabled again after the adoption");
    let listed = ctx.plugins.list().await.expect("list");
    assert!(
        listed
            .iter()
            .all(|plugin| plugin.active && plugin.held.is_none()),
        "{:?}",
        listed.iter().map(|plugin| &plugin.held).collect::<Vec<_>>()
    );
}

// ---------------------------------------------------------------------------------------
// The ledger is one linear chain: every append happens under the authority gate's lock

fn plugin_package(
    key: &ed25519_dalek::SigningKey,
    id: &str,
    version: &str,
    hooks: &[&str],
) -> Vec<u8> {
    let hooks: String = hooks
        .iter()
        .map(|hook| format!("\n[[hooks]]\nname = \"{hook}\"\n"))
        .collect();
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"{version}\"\napi_version = \"0.3\"\n\
         capabilities = [\"entity:read:content\", \"entity:write:content\"]\n{hooks}"
    );
    let component = example_guest("hostile").unwrap_or_else(|error| panic!("{error}"));
    let mut package = Package::new(manifest.into_bytes(), component).expect("package");
    package.sign(key);
    package.to_archive().expect("archive")
}

fn content_caps() -> std::collections::BTreeSet<corlith_plugin::Capability> {
    ["entity:read:content", "entity:write:content"]
        .iter()
        .map(|c| c.parse().expect("capability"))
        .collect()
}

/// One instance's lifecycle for plugin `id`: install, enable, upgrade (staged), approve or
/// reject it, disable, with maintenance runs between; retried on the conflicts two instances
/// may cause (a stale state), never on anything else.
async fn lifecycle(app: &App, key: &ed25519_dalek::SigningKey, id: &str, approve: bool) {
    let ctx = app.context();
    let actor = Actor::testing_operator();
    let plugin = name_of(id);
    governance::plugins::install(
        ctx,
        &actor,
        &plugin_package(key, id, "1.0.0", &["entity.content.access"]),
    )
    .await
    .expect("installed");
    let review = ctx.plugins.review(&plugin).await.expect("review");
    governance::plugins::enable(
        ctx,
        &actor,
        None,
        &plugin,
        content_caps(),
        &review.consent_sha256,
        &review.removed_restrictions,
    )
    .await
    .expect("enabled");
    governance::plugins::maintain(ctx, None)
        .await
        .expect("maintained");
    // An upgrade that adds a hook is staged for review.
    let staged = governance::plugins::install(
        ctx,
        &actor,
        &plugin_package(
            key,
            id,
            "1.1.0",
            &["entity.content.access", "entity.content.saved"],
        ),
    )
    .await
    .expect("staged");
    assert!(staged.staged, "{staged:?}");
    governance::plugins::maintain(ctx, None)
        .await
        .expect("maintained");
    if approve {
        let candidate = ctx
            .plugins
            .review_candidate(&plugin)
            .await
            .expect("candidate");
        governance::plugins::approve(
            ctx,
            &actor,
            None,
            &plugin,
            &staged.version,
            content_caps(),
            &candidate.consent_sha256,
            &candidate.removed_restrictions,
        )
        .await
        .expect("approved");
    } else {
        governance::plugins::reject(ctx, &actor, &plugin)
            .await
            .expect("rejected");
    }
    governance::plugins::maintain(ctx, None)
        .await
        .expect("maintained");
    let removal = ctx.plugins.removal(&plugin).await.expect("removal");
    governance::plugins::disable(
        ctx,
        &actor,
        None,
        &plugin,
        Some(&corlith_kernel::plugins::RemovalConfirmation::from(
            &removal,
        )),
    )
    .await
    .expect("disabled");
}

fn name_of(value: &str) -> corlith_core::Identifier {
    corlith_core::Identifier::new(value).expect("identifier")
}

#[corlith_db::test]
async fn two_instances_append_to_the_ledger_only_under_the_gate_and_it_stays_one_chain(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (key, public) = corlith_plugin::generate_keypair();
    let keyed = Mode {
        production: false,
        key: Some(LEDGER_KEY_HEX),
        allow: false,
    };
    let first = start(&db, dir.path(), &public, &keyed)
        .await
        .expect("first starts");
    let second = start(&db, dir.path(), &public, &keyed)
        .await
        .expect("second starts");
    let (outside_first, outside_second) = (
        first.context().plugins.ledger_appends_outside_gate(),
        second.context().plugins.ledger_appends_outside_gate(),
    );
    assert_eq!(
        (outside_first, outside_second),
        (0, 0),
        "appends at startup"
    );

    // The two instances work on the same database at the same time.
    tokio::join!(
        lifecycle(&first, &key, "alpha", true),
        lifecycle(&second, &key, "beta", false),
    );
    // A key revocation from each side, and a final maintenance run each.
    let operator = Actor::testing_operator();
    let (_, revoked_a) = corlith_plugin::generate_keypair();
    let (_, revoked_b) = corlith_plugin::generate_keypair();
    let (a, b) = tokio::join!(
        governance::plugins::revoke_publisher_key(
            first.context(),
            &operator,
            None,
            &revoked_a,
            "test"
        ),
        governance::plugins::revoke_publisher_key(
            second.context(),
            &operator,
            None,
            &revoked_b,
            "test"
        ),
    );
    a.expect("revoked");
    b.expect("revoked");
    tokio::join!(
        async {
            governance::plugins::maintain(first.context(), None)
                .await
                .expect("maintained")
        },
        async {
            governance::plugins::maintain(second.context(), None)
                .await
                .expect("maintained")
        },
    );
    // Each instance's listing (which looks at probations) is a read.
    first.context().plugins.list().await.expect("list");
    second.context().plugins.list().await.expect("list");

    for (label, app) in [("first", &first), ("second", &second)] {
        assert_eq!(
            app.context().plugins.ledger_appends_outside_gate(),
            0,
            "{label}: ledger entries were appended outside the authority gate's lock"
        );
    }
    drop((first, second));

    // The ledger is one chain that verifies under the key: nothing is held or suspended.
    let third = start(&db, dir.path(), &public, &keyed)
        .await
        .expect("restarts");
    assert!(third.context().plugins.manager().ledger_authenticated());
    let listed = third.context().plugins.list().await.expect("list");
    assert_eq!(listed.len(), 2);
    assert!(
        listed.iter().all(|plugin| plugin.held.is_none()),
        "the ledger forked or was misread: {:?}",
        listed
            .iter()
            .map(|plugin| (&plugin.id, &plugin.held))
            .collect::<Vec<_>>()
    );
    let store = corlith_kernel::plugins::PluginStateTable::new(db.clone());
    let entries = corlith_plugin::PluginStateStore::ledger(&store)
        .await
        .expect("reads")
        .expect("a ledger");
    corlith_plugin::verify_ledger(&entries, None).expect("the ledger is one verifying chain");
}

/// The instrument itself: a lifecycle call that bypasses the gate (the plugin manager's own
/// `revoke_key`, which the authority-writer tripwire keeps out of application code) is counted.
#[corlith_db::test]
async fn the_ledger_append_counter_sees_an_append_outside_the_gate(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (_, public) = corlith_plugin::generate_keypair();
    let app = start(&db, dir.path(), &public, &DEVELOPMENT)
        .await
        .expect("starts");
    let (_, other) = corlith_plugin::generate_keypair();
    app.context()
        .plugins
        .manager()
        .revoke_key(&other, "bypassing the gate")
        .await
        .expect("revoked");
    assert!(app.context().plugins.ledger_appends_outside_gate() > 0);
}

/// The watch over newly activated versions looks for as long as a probation lasts after a change,
/// and no longer. A look that found nothing was committed as a change like any other: the watch
/// began anew each time and never ended, and each look forgot every cached page of the site.
#[corlith_db::test]
async fn the_watch_after_a_change_of_plugins_ends(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (key, public) = corlith_plugin::generate_keypair();
    let limits = corlith_plugin::Limits {
        probation: std::time::Duration::from_millis(100),
        ..corlith_plugin::Limits::default()
    };
    let app = AppBuilder::testing(db)
        .plugins_dir(dir.path())
        .plugin_admission(limits, std::sync::Arc::new(corlith_plugin::SystemClock))
        .settings(move |settings| settings.plugins.trusted_keys = vec![public])
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    let archive = plugin_package(&key, "watched", "1.0.0", &["entity.content.saved"]);
    governance::plugins::install(ctx, &Actor::testing_operator(), &archive)
        .await
        .expect("installed");
    let mut looks = 0;
    while ctx.plugins.maintenance_due(0).await.expect("read") {
        assert!(looks < 200, "the watch never ends");
        looks += 1;
        let done = governance::plugins::maintain(ctx, None).await;
        let done = done.expect("maintained");
        assert!(done.probation.is_empty() && done.promoted.is_empty());
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(looks > 0, "the change began a watch");
}
