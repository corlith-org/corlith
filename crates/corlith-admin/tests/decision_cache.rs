//! Plugin decision caches never outlive what a decision depends on (review T4 follow-up):
//! a plugin-supplied allow is cached; then access is revoked — a role grant removed, the
//! entity unpublished, the plugin's settings changed (in the admin, by a configuration
//! import, or on another server instance), the plugin disabled — and the very next
//! request is decided again.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use common::*;
use corlith_core::Identifier;
use corlith_db::Db;
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::{App, AppBuilder};
use corlith_plugin::testing::example_guest;
use corlith_plugin::{Capability, Package};
use serde_json::{Value, json};

const GRANT: [&str; 4] = [
    "kv",
    "config:read",
    "entity:read:content",
    "entity:write:content",
];

/// The `hostile` guest's spy on `entity.content.access`: it allows, unless its own
/// `deny_access` setting is on.
fn guard_package() -> Vec<u8> {
    let manifest = format!(
        "id = \"guard\"\nname = \"Guard\"\nversion = \"1.0.0\"\napi_version = \"0.3\"\n\
         capabilities = [{}]\n\n[[hooks]]\nname = \"entity.content.access\"\n\n\
         [config.deny_access]\ntype = \"boolean\"\ntitle = \"Deny every access\"\n",
        GRANT.map(|c| format!("\"{c}\"")).join(", ")
    );
    let component = example_guest("hostile").unwrap_or_else(|error| panic!("{error}"));
    Package::new(manifest.into_bytes(), component)
        .expect("package")
        .to_archive()
        .expect("archive")
}

fn guard() -> Identifier {
    Identifier::new("guard").expect("id")
}

async fn instance(db: Db, dir: &Path) -> App {
    AppBuilder::testing(db)
        .module(corlith_admin::AdminModule)
        .plugins_dir(dir)
        .settings(|settings| settings.plugins.allow_unsigned = true)
        .build()
        .await
        .expect("builds")
}

async fn enable_guard(app: &App) {
    let ctx = app.context();
    corlith_kernel::governance::plugins::install(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        &guard_package(),
    )
    .await
    .expect("installed");
    let review = ctx.plugins.review(&guard()).await.expect("review");
    let granted: BTreeSet<Capability> = GRANT
        .iter()
        .map(|c| c.parse().expect("capability"))
        .collect();
    corlith_kernel::governance::plugins::enable(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &guard(),
        granted,
        &review.consent_sha256,
        &[],
    )
    .await
    .expect("enabled");
}

/// An anonymous view of `path` as status code, twice (the second answer comes from the
/// plugin's decision cache).
async fn view_twice(app: &App, path: &str) -> u16 {
    let mut client = visitor(app).await;
    let first = client.inertia_get(path).await.status.as_u16();
    let second = client.inertia_get(path).await.status.as_u16();
    assert_eq!(first, second, "{path}");
    second
}

async fn view(app: &App, path: &str) -> u16 {
    visitor(app).await.inertia_get(path).await.status.as_u16()
}

fn deny_setting() -> BTreeMap<String, Value> {
    BTreeMap::from([("deny_access".to_owned(), json!(true))])
}

#[corlith_db::test]
async fn a_cached_allow_never_outlives_a_revocation(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let app = instance(db.clone(), dir.path()).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    enable_guard(&app).await;

    // The plugin's settings change in the admin.
    let story = article(ctx, "Story", true, None).await;
    let path = format!("/content/{}", story.id);
    assert_eq!(view_twice(&app, &path).await, 200, "allowed and cached");
    corlith_kernel::governance::plugins::save_settings(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &guard(),
        &deny_setting(),
    )
    .await
    .expect("settings saved");
    assert_eq!(
        view(&app, &path).await,
        404,
        "settings: the cached allow was used"
    );
    corlith_kernel::governance::plugins::save_settings(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &guard(),
        &BTreeMap::from([("deny_access".to_owned(), Value::Null)]),
    )
    .await
    .expect("settings cleared");
    assert_eq!(
        view_twice(&app, &path).await,
        200,
        "allowed again and cached"
    );

    // The plugin's settings change by a configuration import.
    let exported = tempfile::tempdir().expect("dir");
    corlith_kernel::config_transfer::export_to_dir(
        ctx,
        &Actor::testing_operator(),
        exported.path(),
    )
    .await
    .expect("exported");
    std::fs::write(
        exported.path().join("plugin.guard.deny_access.yml"),
        "true\n",
    )
    .expect("written");
    let documents =
        corlith_kernel::config_transfer::Documents::from_dir(exported.path()).expect("documents");
    governance::import_config(ctx, &Actor::testing_operator(), documents, false)
        .await
        .expect("imported");
    assert_eq!(
        view(&app, &path).await,
        404,
        "import: the cached allow was used"
    );
    corlith_kernel::governance::plugins::save_settings(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &guard(),
        &BTreeMap::from([("deny_access".to_owned(), Value::Null)]),
    )
    .await
    .expect("settings cleared");

    // A role grant is removed.
    assert_eq!(view_twice(&app, &path).await, 200);
    governance::save_grants(
        ctx,
        &Actor::unattended(root.id),
        BTreeMap::from([("anonymous".to_owned(), Vec::new())]),
        false,
        &[],
    )
    .await
    .expect("revoked");
    assert_eq!(
        view(&app, &path).await,
        404,
        "grant: the cached allow was used"
    );
    governance::grant(
        ctx,
        &Actor::unattended(root.id),
        "anonymous",
        "content.view_published",
        false,
    )
    .await
    .expect("granted again");

    // The entity is unpublished.
    assert_eq!(view_twice(&app, &path).await, 200);
    let entity = ctx.entities.get(story.id).await.expect("exists");
    ctx.entities
        .update(
            entity.id,
            entity.revision_id,
            entity.data().published(false),
            corlith_entity::RevisionMeta::default(),
        )
        .await
        .expect("unpublished");
    assert_eq!(
        view(&app, &path).await,
        404,
        "unpublish: the cached allow was used"
    );

    // The plugin is disabled while its setting denies: nothing restricts any more, and the
    // next request says so (no cached denial either).
    let other = article(ctx, "Other", true, None).await;
    let other_path = format!("/content/{}", other.id);
    assert_eq!(view_twice(&app, &other_path).await, 200);
    corlith_kernel::governance::plugins::save_settings(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &guard(),
        &deny_setting(),
    )
    .await
    .expect("settings saved");
    assert_eq!(
        view_twice(&app, &other_path).await,
        404,
        "denied and cached"
    );
    corlith_kernel::governance::plugins::disable(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &guard(),
        Some(&(&ctx.plugins.removal(&guard()).await.expect("items")).into()),
    )
    .await
    .expect("disabled");
    assert_eq!(
        view(&app, &other_path).await,
        200,
        "disable: a cached denial was used"
    );
}

#[corlith_db::test]
async fn a_cached_allow_never_outlives_a_change_on_another_instance(db: Db) {
    // Two processes: each has its own plugin runtime and admission state (here: its own
    // copy of the plugin directory, as a second server has its own disk).
    let dir = tempfile::tempdir().expect("dir");
    let one = instance(db.clone(), dir.path()).await;
    admin(one.context()).await;
    enable_guard(&one).await;
    let copy = tempfile::tempdir().expect("dir");
    copy_dir(dir.path(), copy.path());
    let two = instance(db, copy.path()).await;
    assert!(
        two.context().plugins.list().await.expect("list")[0].active,
        "the guard runs on two"
    );
    let story = article(one.context(), "Story", true, None).await;
    let path = format!("/content/{}", story.id);
    assert_eq!(
        view_twice(&two, &path).await,
        200,
        "allowed and cached on two"
    );
    // The setting changes on instance one; instance two's very next request is denied.
    corlith_kernel::governance::plugins::save_settings(
        one.context(),
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &guard(),
        &deny_setting(),
    )
    .await
    .expect("settings saved");
    assert_eq!(
        view(&two, &path).await,
        404,
        "another instance's settings change: the cached allow was used"
    );
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("dir");
    for entry in std::fs::read_dir(from).expect("read") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("copy");
        }
    }
}

/// Tripwire (registry of the writers of what plugin decisions depend on, outside the
/// authority gate): configuration is written only by the gate (`governance.rs`, whose
/// lock moves the decision epoch) and by the plugin host's settings and uninstall paths
/// (`host.rs`, which move it with `decisions_changed` or the gate's lock). A new writer
/// elsewhere must be added here — and must move the epoch.
#[test]
fn every_configuration_writer_moves_the_decision_epoch() {
    const WRITERS: &[&str] = &[
        "corlith-kernel/src/governance/mod.rs",
        "corlith-kernel/src/governance/plugins.rs",
        // Roles plugins lend: writes no configuration; reads the plugin's `grantable_roles`
        // in the transaction of `governance.lock_within()` (`loans::lendable`).
        "corlith-kernel/src/governance/loans.rs",
        // Text formats: written only under `governance.lock()` (`text::save_format`,
        // the installation of the built-in formats).
        "corlith-kernel/src/text.rs",
        // Paths settings, patterns and menus: written only under `governance.lock()`
        // (`paths::changes::write_documents`).
        "corlith-kernel/src/paths/changes.rs",
        // Presentations and entry forms: written only under `governance.lock()`
        // (`display::write`), or inside a subtype rename or deletion holding the gate's lock.
        "corlith-kernel/src/display.rs",
        // Editorial settings (the schedule time zone, the longest a preview link may last):
        // written only under `governance.lock()` (`editorial::save_settings`,
        // `editorial::share::save_settings`).
        "corlith-kernel/src/editorial/mod.rs",
        "corlith-kernel/src/editorial/share.rs",
        // The account card settings: written only under `governance.lock()`
        // (`cards::save_settings`).
        "corlith-kernel/src/cards.rs",
        // The services films may play from: written only under `governance.lock()`
        // (`films::save`).
        "corlith-kernel/src/films.rs",
        // The languages: written only under `governance.lock()` (`language::save_settings`).
        "corlith-kernel/src/language/mod.rs",
        // Overrides of the interface's wording: `interface.overrides.*` through the authority
        // gate (`language::interface::save_overrides`).
        "corlith-kernel/src/language/interface.rs",
        // Configuration translation: `config_translation.*` through the authority gate
        // (`language::configuration::save`).
        "corlith-kernel/src/language/configuration.rs",
        // Listings: `listing.*` through the authority gate.
        "corlith-kernel/src/listings.rs",
        // Stage sets: `stage_set.*` through the authority gate.
        "corlith-kernel/src/stages/config.rs",
        // Search settings: `search.settings` through the authority gate (and its default,
        // written once when the module is installed).
        "corlith-kernel/src/search.rs",
        // Where plugins' pages answer: written only under `governance.lock()`
        // (`plugin_public::addresses`).
        "corlith-kernel/src/plugin_public/addresses.rs",
        // The site's theme, theme settings and placements: written only under
        // `governance.lock()` (`themes::changes::use_theme`, `save_settings`,
        // `themes::placements::save`).
        "corlith-kernel/src/themes/changes.rs",
        "corlith-kernel/src/themes/placements.rs",
        // The site's styles: `design.site.update` through the authority gate
        // (`design::site::save`).
        "corlith-kernel/src/design/site.rs",
        // The image renditions: `media.renditions.update` through the authority gate
        // (`renditions::change`; `a_change_of_the_renditions_decides_again_everywhere`).
        "corlith-kernel/src/renditions.rs",
        // What a new site starts with: two markers, each written once before any module is
        // installed (`media::made_with`). No decision reads them.
        "corlith-kernel/src/media.rs",
    ];
    let root =
        std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("..")).expect("root");
    let mut found = BTreeSet::new();
    for krate in ["corlith-kernel", "corlith-admin", "corlith-cli"] {
        let mut stack = vec![root.join(krate).join("src")];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).expect("dir") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                // The tools' scans are a test module of their own: they name writers to look
                // for them, and write nothing.
                if path.ends_with(Path::new("tools").join("scan.rs")) {
                    continue;
                }
                let source = std::fs::read_to_string(&path).expect("source");
                let writes = source.lines().any(|line| {
                    let code = line.split("//").next().unwrap_or_default();
                    code.contains("config.set(")
                        || code.contains("config.delete(")
                        || code.contains("import_from_dir")
                        || code.contains("import_values")
                        || code.contains("config.on(")
                });
                if writes {
                    let relative = path
                        .strip_prefix(&root)
                        .expect("inside")
                        .to_string_lossy()
                        .replace('\\', "/");
                    assert!(
                        source.contains("decisions_changed(")
                            || source.contains("governance.lock()")
                            // The same lock and the same end, with a bounded wait.
                            || source.contains("governance.lock_within("),
                        "{relative} writes configuration without moving the decision epoch"
                    );
                    found.insert(relative);
                }
            }
        }
    }
    let expected: BTreeSet<String> = WRITERS.iter().map(|w| (*w).to_owned()).collect();
    assert_eq!(
        found, expected,
        "configuration writers changed: review them, then update WRITERS"
    );
}

/// Fourth review F5 exploit: a plugin's decision on one entity depends on other data
/// (a tenancy plugin reads a membership). On instance one that data changes together with
/// an entity save, delete or revert; instance two must decide again on its very next
/// request, never serving its cached allow. (The plugin's input is written here as its
/// own setting, directly, so only the entity change can move the shared epoch.)
#[corlith_db::test]
async fn f5_an_entity_change_on_one_instance_reaches_the_other_at_once(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let one = instance(db.clone(), dir.path()).await;
    admin(one.context()).await;
    enable_guard(&one).await;
    let copy = tempfile::tempdir().expect("dir");
    copy_dir(dir.path(), copy.path());
    let two = instance(db, copy.path()).await;
    let ctx = one.context();
    let story = article(ctx, "Story", true, None).await;
    let membership = article(ctx, "Membership", true, None).await;
    let path = format!("/content/{}", story.id);
    assert_eq!(
        view_twice(&two, &path).await,
        200,
        "allowed and cached on two"
    );

    // The membership ends: the plugin's input changes, then the entity is saved on one.
    ctx.config
        .set("plugin.guard.deny_access", &json!(true))
        .await
        .expect("written");
    assert_eq!(
        view(&two, &path).await,
        200,
        "two still holds its cached allow"
    );
    let current = ctx.entities.get_raw(membership.id).await.expect("exists");
    let saved = ctx
        .entities
        .update(
            current.id,
            current.revision_id,
            current.data().published(false),
            corlith_entity::RevisionMeta::default(),
        )
        .await
        .expect("saved");
    assert_eq!(
        view(&two, &path).await,
        404,
        "F5: another instance's entity save left the cached allow in place"
    );

    // Membership restored (input changes back), then a revert on one.
    ctx.config
        .set("plugin.guard.deny_access", &json!(false))
        .await
        .expect("written");
    assert_eq!(view(&two, &path).await, 404, "two holds its cached denial");
    ctx.entities
        .revert_to_revision(
            membership.id,
            membership.revision_id,
            corlith_entity::RevisionMeta::default(),
        )
        .await
        .expect("reverted");
    assert_eq!(
        view_twice(&two, &path).await,
        200,
        "F5: another instance's revert was not seen"
    );
    drop(saved);

    // The input changes again, then the membership is deleted on one.
    ctx.config
        .set("plugin.guard.deny_access", &json!(true))
        .await
        .expect("written");
    ctx.entities.delete(membership.id).await.expect("deleted");
    assert_eq!(
        view(&two, &path).await,
        404,
        "F5: another instance's entity delete left the cached allow in place"
    );
}

/// A change of the image renditions on one instance (added, changed, removed) moves the decision
/// epoch: another instance decides again on its very next request. (The plugin's input is written
/// as its own setting, directly, so only the renditions' change can move the shared epoch.)
#[corlith_db::test]
async fn a_change_of_the_renditions_decides_again_everywhere(db: Db) {
    use corlith_kernel::renditions::{self, Change};
    use corlith_media::rendition::{ImageRendition, Operation};
    let dir = tempfile::tempdir().expect("dir");
    let one = instance(db.clone(), dir.path()).await;
    admin(one.context()).await;
    enable_guard(&one).await;
    let copy = tempfile::tempdir().expect("dir");
    copy_dir(dir.path(), copy.path());
    let two = instance(db, copy.path()).await;
    let ctx = one.context();
    let story = article(ctx, "Story", true, None).await;
    let path = format!("/content/{}", story.id);
    let card = |width| {
        let scale = Operation::Scale {
            width: Some(width),
            height: None,
            upscale: false,
        };
        ImageRendition::new(name("card"), vec![scale])
    };
    let (mut answer, mut denies) = (200, false);
    assert_eq!(view_twice(&two, &path).await, answer, "cached on two");
    for change in [
        Change::Add(card(4)),
        Change::Replace(card(5)),
        Change::Remove(name("card")),
    ] {
        denies = !denies;
        ctx.config
            .set("plugin.guard.deny_access", &json!(denies))
            .await
            .expect("written");
        assert_eq!(view(&two, &path).await, answer, "two holds what it decided");
        let what = format!("{change:?}");
        renditions::change(ctx, &Actor::testing_operator(), change)
            .await
            .expect("changed");
        answer = if denies { 404 } else { 200 };
        assert_eq!(view_twice(&two, &path).await, answer, "{what}");
    }
}
