//! Seventh review, kernel side of the plugin findings: exploit tests written before the fixes
//! (each names the finding it proves).
//!
//! * **X13** — while a ledger key adoption waits for the operator, plugin actions through the
//!   gate append nothing, so the adoption stays possible; once adopted, plugins run again.
//! * **X14** — a refused release's soak-clock reset is committed by the gate, not rolled back
//!   with the refusal.

use corlith_core::settings::SecretText;
use corlith_core::{Error, Identifier};
use corlith_db::Db;
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::{App, AppBuilder, AppContext};
use corlith_plugin::testing::example_guest;
use corlith_plugin::{Capability, LedgerEntry, Package, PluginStateStore};
use ed25519_dalek::SigningKey;

const LEDGER_KEY_HEX: &str = "0707070707070707070707070707070707070707070707070707070707070707";

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

/// The `hostile` guest as plugin `id` at `version`, with `capabilities`, `hooks` and
/// `dependencies` (`id = "requirement"` pairs).
fn package(
    key: &SigningKey,
    id: &str,
    version: &str,
    capabilities: &[&str],
    hooks: &[&str],
    dependencies: &[(&str, &str)],
) -> Vec<u8> {
    let capabilities = capabilities
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let mut manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"{version}\"\napi_version = \"0.3\"\n\
         capabilities = [{capabilities}]\n"
    );
    if !dependencies.is_empty() {
        let list = dependencies
            .iter()
            .map(|(name, requirement)| format!("{name} = \"{requirement}\""))
            .collect::<Vec<_>>()
            .join(", ");
        manifest.push_str(&format!("dependencies = {{ {list} }}\n"));
    }
    for hook in hooks {
        manifest.push_str(&format!("\n[[hooks]]\nname = \"{hook}\"\n"));
    }
    let component = example_guest("hostile").unwrap_or_else(|error| panic!("{error}"));
    let mut package = Package::new(manifest.into_bytes(), component).expect("package");
    package.sign(key);
    package.to_archive().expect("archive")
}

fn caps(list: &[&str]) -> std::collections::BTreeSet<Capability> {
    list.iter()
        .map(|c| c.parse().expect("capability"))
        .collect()
}

async fn start(db: &Db, dir: &std::path::Path, trusted: &str, keyed: bool) -> App {
    let trusted = trusted.to_owned();
    AppBuilder::testing(db.clone())
        .plugins_dir(dir)
        .settings(move |settings| {
            settings.plugins.trusted_keys = vec![trusted];
            settings.plugins.ledger_key = keyed.then(|| SecretText::new(LEDGER_KEY_HEX));
        })
        .build()
        .await
        .expect("starts")
}

async fn install(
    ctx: &AppContext,
    bytes: &[u8],
) -> corlith_core::Result<corlith_plugin::InstalledPlugin> {
    governance::plugins::install(ctx, &Actor::testing_operator(), bytes).await
}

async fn enable(ctx: &AppContext, id: &str, granted: &[&str]) {
    let review = ctx.plugins.review(&name(id)).await.expect("review");
    governance::plugins::enable(
        ctx,
        &Actor::testing_operator(),
        None,
        &name(id),
        caps(granted),
        &review.consent_sha256,
        &review.removed_restrictions,
    )
    .await
    .expect("enabled");
}

async fn ledger(db: &Db) -> Vec<LedgerEntry> {
    let store = corlith_kernel::plugins::PluginStateTable::new(db.clone());
    store
        .ledger()
        .await
        .expect("reads")
        .expect("a separate ledger")
}

async fn audited(ctx: &AppContext, action: &str) -> usize {
    governance::audit_log(
        ctx,
        &governance::AuditQuery {
            action: Some(action.to_owned()),
            limit: 50,
            ..governance::AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries
    .len()
}

// ---------------------------------------------------------------------------------------
// X14

/// Every soak-clock entry the ledger records for `contents`, oldest first: `Some(since)`
/// started, `None` reset.
fn soak_entries(entries: &[LedgerEntry], contents: &str) -> Vec<Option<u64>> {
    entries
        .iter()
        .filter_map(|entry| match entry {
            LedgerEntry::Soak {
                contents_sha256,
                since,
                ..
            } if contents_sha256.eq_ignore_ascii_case(contents) => Some(*since),
            _ => None,
        })
        .collect()
}

fn contents_of(bytes: &[u8]) -> String {
    Package::from_archive(bytes)
        .expect("package")
        .contents_digest()
}

/// A release refused because replacing the running version breaks its dependencies (the
/// refusal the kernel's settings can reach; a refusing install gate takes the same path through
/// the gate) resets its soak clock, and the reset is committed: offered again, it soaks afresh.
#[corlith_db::test]
async fn x14_a_release_refused_for_its_dependencies_does_not_keep_its_soak_clock(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (key, public) = corlith_plugin::generate_keypair();
    let app = AppBuilder::testing(db.clone())
        .plugins_dir(dir.path())
        .settings(move |settings| {
            settings.plugins.trusted_keys = vec![public];
            settings.plugins.ledger_key = Some(SecretText::new(LEDGER_KEY_HEX));
            // A day's soak, measured by the system clock.
            settings.plugins.release_age.minimum_hours = 24;
        })
        .build()
        .await
        .expect("starts");
    let ctx = app.context();
    for id in ["dep", "slow"] {
        install(
            ctx,
            &package(&key, id, "1.0.0", &["kv"], &["page.props"], &[]),
        )
        .await
        .expect("installs");
        enable(ctx, id, &["kv"]).await;
    }
    // 1.1 requires `dep`, which is enabled: nothing to review, so it soaks.
    let release = package(
        &key,
        "slow",
        "1.1.0",
        &["kv"],
        &["page.props"],
        &[("dep", "^1")],
    );
    let contents = contents_of(&release);
    assert!(install(ctx, &release).await.expect("installs").staged);
    let started = soak_entries(&ledger(&db).await, &contents);
    assert!(matches!(started.as_slice(), [Some(_)]), "{started:?}");

    // `dep` is disabled; offered again, replacing the running version is refused.
    governance::plugins::disable(ctx, &Actor::testing_operator(), None, &name("dep"), None)
        .await
        .expect("disabled");
    let refused = install(ctx, &release).await;
    assert!(refused.is_err(), "{refused:?}");
    let after = soak_entries(&ledger(&db).await, &contents);
    assert!(
        matches!(after.as_slice(), [Some(_), None]),
        "X14: the reset of a refused release's soak clock was rolled back with the refusal: {after:?}"
    );
    assert_eq!(
        audited(ctx, "plugin.install_refused").await,
        1,
        "the refusal is audited"
    );
    assert_eq!(ctx.plugins.ledger_appends_outside_gate(), 0);

    // Offered again once `dep` is back: a fresh clock, not the one from before the refusal.
    enable(ctx, "dep", &["kv"]).await;
    assert!(install(ctx, &release).await.expect("installs").staged);
    let again = soak_entries(&ledger(&db).await, &contents);
    assert!(
        matches!(again.as_slice(), [Some(_), None, Some(_)]),
        "{again:?}"
    );
}

// ---------------------------------------------------------------------------------------
// X13

/// A site set up without a key (`tenancy` enabled), then a pin appended beyond the head last
/// exported, then restarted with the key: the adoption waits. Returns the app and the forged
/// entry's hash.
async fn pending(db: &Db, dir: &std::path::Path) -> (App, String, String) {
    let (key, public) = corlith_plugin::generate_keypair();
    let (_, other_public) = corlith_plugin::generate_keypair();
    let unkeyed = start(db, dir, &public, false).await;
    install(
        unkeyed.context(),
        &package(
            &key,
            "tenancy",
            "1.0.0",
            &["entity:read:content", "entity:write:content"],
            &["entity.content.access"],
            &[],
        ),
    )
    .await
    .expect("installs");
    enable(
        unkeyed.context(),
        "tenancy",
        &["entity:read:content", "entity:write:content"],
    )
    .await;
    drop(unkeyed);
    let entries = ledger(db).await;
    let tip = entries
        .last()
        .map(corlith_plugin::entry_hash)
        .expect("entries");
    let forged: LedgerEntry = serde_json::from_value(serde_json::json!({
        "kind": "pin", "id": "tenancy", "key": other_public, "version": "1.0.0",
        "reason": serde_json::to_value(corlith_plugin::PinReason::Approved).expect("reason"),
        "prev": tip, "seq": entries.len(),
    }))
    .expect("an entry");
    let hash = corlith_plugin::entry_hash(&forged);
    corlith_kernel::plugins::PluginStateTable::new(db.clone())
        .append_ledger(&[forged])
        .await
        .expect("appended");
    (start(db, dir, &public, true).await, hash, public)
}

fn authenticated(entries: &[LedgerEntry]) -> usize {
    let key = corlith_plugin::LedgerKey::from_hex(LEDGER_KEY_HEX).expect("key");
    entries.iter().filter(|entry| entry.authentic(&key)).count()
}

#[corlith_db::test]
async fn x13_gated_plugin_actions_while_an_adoption_waits_keep_it_possible(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (app, forged, public) = pending(&db, dir.path()).await;
    let ctx = app.context().clone();
    assert!(ctx.plugins.manager().ledger_adoption_pending());
    assert_eq!(
        authenticated(&ledger(&db).await),
        0,
        "the start appended an authenticated entry"
    );

    // Plugin actions through the gate while it waits: a revocation, a maintenance run.
    let (_, revoked) = corlith_plugin::generate_keypair();
    governance::plugins::revoke_publisher_key(
        &ctx,
        &Actor::testing_operator(),
        None,
        &revoked,
        "incident",
    )
    .await
    .expect("a revocation is not refused");
    governance::plugins::maintain(&ctx, None)
        .await
        .expect("maintains");
    assert_eq!(
        authenticated(&ledger(&db).await),
        0,
        "X13: a gated plugin action appended an authenticated entry while the adoption waited"
    );
    assert_eq!(ctx.plugins.ledger_appends_outside_gate(), 0);
    // The entry appended beyond the head is still beyond it: the actions did not re-anchor it.
    let surplus = governance::plugins::ledger_adoption_surplus(&ctx)
        .await
        .expect("surplus");
    assert_eq!(
        surplus
            .iter()
            .map(|entry| entry.entry_sha256.clone())
            .collect::<Vec<_>>(),
        std::slice::from_ref(&forged),
        "a plugin action while the adoption waited re-anchored the surplus entry"
    );
    drop((ctx, app));

    // A restart while it waits does not adopt it automatically either.
    let app = start(&db, dir.path(), &public, true).await;
    let ctx = app.context().clone();
    assert!(
        ctx.plugins.manager().ledger_adoption_pending(),
        "the surplus entry was adopted at the restart"
    );
    assert_eq!(audited(&ctx, "plugin.ledger_key.adopt").await, 0);

    // The operator decides: the adoption succeeds, and the plugin runs again at once.
    governance::plugins::adopt_ledger(
        &ctx,
        &Actor::testing_operator(),
        &corlith_plugin::AdoptionDecision {
            accept: vec![],
            reject: vec![forged],
        },
    )
    .await
    .expect("X13: the adoption was refused after plugin actions while it waited");
    assert!(!ctx.plugins.manager().ledger_adoption_pending());
    let listed = ctx.plugins.list().await.expect("list");
    assert!(
        listed
            .iter()
            .all(|plugin| plugin.active && plugin.held.is_none()),
        "the plugin needs a manual re-enable after the adoption: {:?}",
        listed
            .iter()
            .map(|plugin| (&plugin.id, &plugin.held))
            .collect::<Vec<_>>()
    );
    assert!(
        ctx.plugins
            .revoked_keys()
            .await
            .expect("keys")
            .contains_key(&revoked)
    );
    assert_eq!(
        ctx.plugins.ledger_appends_outside_gate(),
        0,
        "the reopen after the adoption appended outside the gate"
    );
    let entries = ledger(&db).await;
    assert!(
        entries
            .iter()
            .any(|entry| matches!(entry, LedgerEntry::Revocation { key, .. } if *key == revoked)),
        "the revocation taken while the adoption waited is in the ledger after it"
    );
    corlith_plugin::verify_ledger(&entries, None).expect("one verifying chain");
    drop(app);

    // And after a restart.
    let again = start(&db, dir.path(), &public, true).await;
    let listed = again.context().plugins.list().await.expect("list");
    assert!(
        listed
            .iter()
            .all(|plugin| plugin.active && plugin.held.is_none()),
        "{listed:?}"
    );
}

// ---------------------------------------------------------------------------------------
// W9 (sixth review): precompiling never compiles what the install would charge to a budget

/// The `hostile` guest with a custom section naming `n` appended: a different component (and
/// so a different compile) each time, with the same behaviour.
fn unique_component(n: u8) -> Vec<u8> {
    let mut component = example_guest("hostile").unwrap_or_else(|error| panic!("{error}"));
    let name = b"corlith-test";
    let payload = [n];
    let size = 1 + name.len() + payload.len();
    component.push(0);
    component.push(u8::try_from(size).expect("small"));
    component.push(u8::try_from(name.len()).expect("small"));
    component.extend_from_slice(name);
    component.extend_from_slice(&payload);
    component
}

fn package_with(key: &SigningKey, version: &str, component: Vec<u8>) -> Vec<u8> {
    let manifest = format!(
        "id = \"p\"\nname = \"p\"\nversion = \"{version}\"\napi_version = \"0.3\"\n\
         capabilities = [\"kv\"]\n\n[[hooks]]\nname = \"page.props\"\n"
    );
    let mut package = Package::new(manifest.into_bytes(), component).expect("package");
    package.sign(key);
    package.to_archive().expect("archive")
}

#[corlith_db::test]
async fn w9_precompiling_does_not_compile_past_a_foreign_signers_budget(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (first, first_public) = corlith_plugin::generate_keypair();
    let (other, other_public) = corlith_plugin::generate_keypair();
    let app = AppBuilder::testing(db.clone())
        .plugins_dir(dir.path())
        .settings(move |settings| {
            settings.plugins.trusted_keys = vec![first_public, other_public];
        })
        .build()
        .await
        .expect("starts");
    let ctx = app.context();
    install(ctx, &package_with(&first, "1.0.0", unique_component(200)))
        .await
        .expect("installs");
    // Another trusted key's packages for `p` stage as publisher changes, each compile charged
    // to that key's hourly budget, until it is used up.
    let mut n = 0u8;
    loop {
        let staged = install(
            ctx,
            &package_with(&other, &format!("2.{n}.0"), unique_component(n)),
        )
        .await;
        match staged {
            Ok(staged) => assert!(
                staged.staged && staged.publisher_change.is_some(),
                "{staged:?}"
            ),
            Err(Error::Conflict(message)) if message.contains("compiled") => break,
            Err(error) => panic!("{error}"),
        }
        n += 1;
        assert!(n < 64, "the compile budget never ran out");
    }
    // Past the budget, every further upload is refused, and none may be compiled first.
    let runtime = corlith_kernel::plugins::cached_runtime(dir.path()).expect("runtime");
    let before = runtime
        .compile_cache_stats()
        .expect("a compile cache")
        .compiled;
    for more in 0..3u8 {
        let refused = install(
            ctx,
            &package_with(&other, &format!("3.{more}.0"), unique_component(100 + more)),
        )
        .await;
        assert!(
            matches!(&refused, Err(Error::Conflict(message)) if message.contains("compiled")),
            "{refused:?}"
        );
    }
    let after = runtime
        .compile_cache_stats()
        .expect("a compile cache")
        .compiled;
    assert_eq!(
        after, before,
        "W9: packages of a trusted key that is not the pinned one were compiled past its budget"
    );
}

// ---------------------------------------------------------------------------------------
// Open item: what a manager appends while it opens is serialized under the gate

/// A revocation recorded only outside the database (the revocation file) is appended to the
/// ledger by the manager's open at startup, and by its rebuild in another running instance:
/// both under the gate's lock, never outside it (two instances starting at once could fork the
/// ledger otherwise).
#[corlith_db::test]
async fn appends_a_manager_makes_while_it_opens_are_made_under_the_gate(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (key, public) = corlith_plugin::generate_keypair();
    let first = start(&db, dir.path(), &public, true).await;
    install(
        first.context(),
        &package(&key, "p", "1.0.0", &["kv"], &["page.props"], &[]),
    )
    .await
    .expect("installs");
    let second = start(&db, dir.path(), &public, true).await;
    // A key revoked outside the database only.
    let (_, revoked) = corlith_plugin::generate_keypair();
    std::fs::write(
        dir.path().join(corlith_kernel::plugins::REVOCATION_FILE),
        format!("{revoked}\tincident\n"),
    )
    .expect("writes");
    let third = start(&db, dir.path(), &public, true).await;
    assert_eq!(
        third.context().plugins.ledger_appends_outside_gate(),
        0,
        "the open at startup appended outside the gate"
    );
    let entries = ledger(&db).await;
    assert!(
        entries
            .iter()
            .any(|entry| matches!(entry, LedgerEntry::Revocation { key, .. } if *key == revoked)),
        "the revocation reached the ledger"
    );
    corlith_plugin::verify_ledger(&entries, None).expect("one verifying chain");
    // The running instances rebuild after the change (their own refresh) under the gate too.
    for app in [&first, &second] {
        app.context().plugins.refresh().await.expect("refreshes");
        assert_eq!(app.context().plugins.ledger_appends_outside_gate(), 0);
    }
}

/// Third review T17 kept: with rebuilds opened under the gate, the request path must still
/// never wait for it. Another instance changes the plugins while this one's gate is held; a
/// request here picks the change up (a rebuild that writes nothing) without waiting.
#[corlith_db::test]
async fn the_request_path_rebuilds_without_waiting_for_the_gate(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (key, public) = corlith_plugin::generate_keypair();
    let here = start(&db, dir.path(), &public, true).await;
    let elsewhere = start(&db, dir.path(), &public, true).await;
    install(
        elsewhere.context(),
        &package(&key, "p", "1.0.0", &["kv"], &["page.props"], &[]),
    )
    .await
    .expect("installs");
    let ctx = here.context().clone();
    let stored = corlith_kernel::plugins::stored_revision(&db)
        .await
        .expect("revision");
    assert_ne!(
        ctx.plugins.revision(),
        stored,
        "this instance has not seen the change yet"
    );
    let held = ctx.governance.lock().await.expect("the gate");
    let served = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        ctx.plugins.asset(
            &name("p"),
            &"1.0.0".parse().expect("version"),
            "missing.css",
        ),
    )
    .await;
    assert!(
        served.is_ok(),
        "the request path waited for the authority gate"
    );
    assert_eq!(
        ctx.plugins.revision(),
        stored,
        "the request picked the change up"
    );
    drop(held);
}
