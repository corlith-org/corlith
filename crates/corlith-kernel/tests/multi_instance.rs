//! Two application instances on one database (and one plugin directory), as when several
//! servers run, or the command line changes plugins while a server runs: each notices the
//! other's plugin changes without a restart, and a stale instance can never overwrite them.

use corlith_kernel::governance::Actor;
use std::time::Duration;

use corlith_core::{Error, Identifier};
use corlith_db::Db;
use corlith_kernel::{App, AppBuilder};
use corlith_plugin::testing::{example_guest, examples_dir};
use corlith_plugin::{Capability, Package, PluginStatus};

fn hello() -> Vec<u8> {
    let manifest = std::fs::read(examples_dir().join("hello/plugin.toml")).expect("manifest");
    let component = example_guest("hello").unwrap_or_else(|error| panic!("{error}"));
    Package::new(manifest, component)
        .expect("package")
        .to_archive()
        .expect("archive")
}

async fn instance(db: Db, dir: &std::path::Path, watch: Option<Duration>) -> App {
    AppBuilder::testing(db)
        .plugins_dir(dir)
        .plugin_watch(watch)
        .settings(|settings| settings.plugins.allow_unsigned = true)
        .build()
        .await
        .expect("builds")
}

fn hello_id() -> Identifier {
    Identifier::new("hello").expect("id")
}

fn requested() -> std::collections::BTreeSet<Capability> {
    ["log", "kv"]
        .iter()
        .map(|c| c.parse().expect("capability"))
        .collect()
}

#[corlith_db::test]
async fn instances_follow_each_others_plugin_changes(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let one = instance(db.clone(), dir.path(), None).await;
    let two = instance(db, dir.path(), None).await;
    let (a, b) = (one.context(), two.context());
    let id = hello_id();

    corlith_kernel::governance::plugins::install(
        a,
        &corlith_kernel::governance::Actor::testing_operator(),
        &hello(),
    )
    .await
    .expect("installed by one");
    let revision = a.plugins.revision();
    assert!(revision > 0);
    // The other instance has not looked yet; any plugin call makes it look.
    assert_ne!(b.plugins.revision(), revision);
    let listed = b.plugins.list().await.expect("list");
    assert_eq!(listed.len(), 1, "seen by two");
    assert_eq!(b.plugins.revision(), revision);
    assert!(!b.plugins.refresh().await.expect("refresh"), "nothing new");

    // Enabled on two: one starts it (hooks and permissions registered) when it refreshes.
    enable(b, &id).await.expect("enabled by two");
    assert!(
        !a.permissions
            .all()
            .iter()
            .any(|p| p.provider == "plugin:hello")
    );
    assert!(a.plugins.refresh().await.expect("refresh"));
    let on_one = a.plugins.list().await.expect("list");
    assert_eq!(on_one[0].status, PluginStatus::Enabled);
    assert!(on_one[0].active, "running on one");

    // A stale instance cannot overwrite a change made elsewhere: its write is refused
    // and it reloads, so a retry acts on the current state.
    let stale = b.plugins.manager();
    corlith_kernel::governance::plugins::disable(
        a,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &id,
        None,
    )
    .await
    .expect("disabled by one");
    let digest = stale.review(&id).await.expect("review").consent_sha256;
    let refused = stale
        .enable_reviewed(&id, requested(), &digest)
        .await
        .expect_err("stale write refused");
    assert!(matches!(refused, Error::Conflict(_)), "{refused}");
    let state = b.plugins.list().await.expect("list");
    assert_eq!(state[0].status, PluginStatus::Disabled, "two reloaded");
    assert!(!state[0].active);

    // A lifecycle call through the wrapper picks up the change before acting.
    enable(a, &id).await.expect("enabled");
    corlith_kernel::governance::plugins::disable(
        b,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &id,
        None,
    )
    .await
    .expect("two acts on fresh state");
    a.plugins.refresh().await.expect("refresh");
    assert_eq!(
        a.plugins.list().await.expect("list")[0].status,
        PluginStatus::Disabled
    );

    // Uninstalled elsewhere: gone here after the next check.
    corlith_kernel::governance::plugins::uninstall(a, &Actor::testing_operator(), None, &id, None)
        .await
        .expect("uninstalled");
    assert!(b.plugins.list().await.expect("list").is_empty());
    assert!(b.plugins.manager().list().await.expect("list").is_empty());
}

#[corlith_db::test]
async fn the_watcher_picks_up_changes_on_its_own(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let server = instance(db.clone(), dir.path(), Some(Duration::from_millis(50))).await;
    let cli = instance(db, dir.path(), None).await;
    corlith_kernel::governance::plugins::install(
        cli.context(),
        &corlith_kernel::governance::Actor::testing_operator(),
        &hello(),
    )
    .await
    .expect("installed");
    enable(cli.context(), &hello_id()).await.expect("enabled");
    let target = cli.context().plugins.revision();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while server.context().plugins.revision() != target {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the server never noticed"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        server
            .context()
            .hooks
            .providers("page.props")
            .iter()
            .any(|p| p == "plugin:hello"),
        "its hooks run on the server"
    );
    // Debug output names the wiring, never secrets.
    assert!(format!("{:?}", server.context().plugins).contains("Plugins"));
}

/// Enable with everything requested, bound to the reviewed manifest (as the admin does).
async fn enable(
    ctx: &corlith_kernel::AppContext,
    id: &corlith_core::Identifier,
) -> corlith_core::Result<()> {
    let digest = ctx.plugins.review(id).await?.consent_sha256;
    corlith_kernel::governance::plugins::enable(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        id,
        requested(),
        &digest,
        &[],
    )
    .await
}

/// Third review T17: plugin routes and assets never wait for a lifecycle operation (an
/// install that compiles holds the lifecycle lock for a long time).
#[corlith_db::test]
async fn t17_requests_never_wait_for_a_lifecycle_operation(db: Db) {
    let app = corlith_kernel::AppBuilder::testing(db)
        .build()
        .await
        .expect("builds");
    let plugins = std::sync::Arc::clone(&app.context().plugins);
    let _install = plugins.hold_lifecycle().await;
    let id = corlith_core::Identifier::new("absent").expect("id");
    let version = semver::Version::new(1, 0, 0);
    let answered = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        plugins.asset(&id, &version, "app.js"),
    )
    .await
    .expect("answered while the lifecycle lock is held");
    assert!(answered.is_err(), "no such plugin");
}

/// Instances sharing a plugin directory still keep their uploaded files in a temporary
/// directory of their own, never in the working directory (`storage/files`, the default),
/// unless the test chose one.
#[corlith_db::test]
async fn a_shared_plugin_directory_keeps_uploaded_files_out_of_the_working_directory(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let default = corlith_core::settings::StorageSettings::default().files_dir;
    let shared = instance(db.clone(), dir.path(), None).await;
    let files = &shared.context().settings.storage.files_dir;
    assert_ne!(files, &default);
    assert!(files.is_absolute(), "{}", files.display());
    assert!(!files.starts_with(dir.path()), "{}", files.display());
    let chosen = dir.path().join("chosen");
    let app = AppBuilder::testing(db)
        .plugins_dir(dir.path())
        .settings({
            let chosen = chosen.clone();
            move |settings| settings.storage.files_dir = chosen
        })
        .build()
        .await
        .expect("builds");
    assert_eq!(app.context().settings.storage.files_dir, chosen);
}
