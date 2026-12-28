//! Eighty-fourth review, part 2 (renditions): the exploits of BZ1, and the attacks that held.

use std::collections::BTreeMap;

use corlith_auth::{NewRole, NewUser, User};
use corlith_core::{Error, Identifier, Permission};
use corlith_db::Db;
use corlith_display::document::{Component, LabelPlacement, Presentation};
use corlith_entity::{FieldDefinition, Subtype};
use corlith_kernel::config_transfer::Documents;
use corlith_kernel::governance::{
    self, Actor, AuditQuery, Bearer, Origin, Source, audit_log, undo,
};
use corlith_kernel::media::{MEDIA_ADMINISTER, MEDIA_UPLOAD};
use corlith_kernel::renditions::{self, Change, DOCUMENT};
use corlith_kernel::tools::{Front, Invoker};
use corlith_kernel::{App, AppBuilder, AppContext, Module};
use corlith_media::rendition::{ImageRendition, Operation};
use serde_json::{Value, json};

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

fn scaled(named: &str, width: u32) -> ImageRendition {
    ImageRendition::new(
        name(named),
        vec![Operation::Scale {
            width: Some(width),
            height: None,
            upscale: false,
        }],
    )
}

/// Declares who reads the audit log, as the administration module does.
struct AuditLog;

impl Module for AuditLog {
    fn name(&self) -> &'static str {
        "audit_log"
    }

    fn version(&self) -> &'static str {
        "1.0.0"
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &["system"]
    }

    fn permissions(&self) -> Vec<Permission> {
        vec![Permission::new("audit_log", "audit.view", "Audit log")]
    }
}

async fn built(db: Db) -> App {
    AppBuilder::testing(db)
        .module(AuditLog)
        .build()
        .await
        .expect("builds")
}

async fn account(ctx: &AppContext, username: &str, permissions: &[&str]) -> User {
    governance::create_role(
        ctx,
        &Actor::testing_operator(),
        NewRole {
            name: username.to_owned(),
            label: username.to_owned(),
            position: 0,
            is_admin: false,
        },
    )
    .await
    .expect("role");
    governance::save_grants(
        ctx,
        &Actor::testing_operator(),
        BTreeMap::from([(
            username.to_owned(),
            permissions.iter().map(|p| (*p).to_owned()).collect(),
        )]),
        true,
        &[],
    )
    .await
    .expect("grants");
    let user = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new(
                username,
                format!("{username}@example.com"),
                "correct horse battery staple",
            ),
        )
        .await
        .expect("user");
    ctx.users
        .assign_roles(&corlith_auth::testing::authorized(), user.id, [username])
        .await
        .expect("assigned");
    user
}

async fn actor(ctx: &AppContext, user: &User) -> Actor {
    Actor::principal(&ctx.access.principal_for(Some(user.id)).await.expect("who"))
}

async fn names(ctx: &AppContext) -> Vec<String> {
    let held = ctx.media.renditions().await.expect("renditions");
    held.iter().map(|one| one.name.to_string()).collect()
}

/// A presentation of `album` whose picture is shown in `rendition`.
fn shown_in(rendition: &str) -> Presentation {
    Presentation {
        entity_type: name("content"),
        subtype: name("album"),
        name: name("full"),
        label: "Full".to_owned(),
        components: vec![Component {
            field: name("cover"),
            presenter: name("image"),
            settings: json!({ "rendition": rendition }),
            label: LabelPlacement::None,
            section: None,
        }],
        hidden: Vec::new(),
        sections: Vec::new(),
        byline: true,
    }
}

async fn albums(ctx: &AppContext) {
    let subtype = Subtype::new(name("content"), name("album"), "Album")
        .with_field(FieldDefinition::new(name("cover"), "Cover", name("image")));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("subtype");
}

/// The newest record of a change of the renditions.
async fn last_change(ctx: &AppContext) -> governance::AuditEntry {
    audit_log(
        ctx,
        &AuditQuery {
            action: Some("media.renditions.update".to_owned()),
            limit: 50,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit")
    .entries
    .into_iter()
    .max_by_key(|entry| entry.seq)
    .expect("a record")
}

/// `card` is added as the site's first change of its renditions, and a presentation names it.
async fn card(ctx: &AppContext) {
    albums(ctx).await;
    renditions::change(
        ctx,
        &Actor::testing_operator(),
        Change::Add(scaled("card", 4)),
    )
    .await
    .expect("added");
    corlith_kernel::display::save_presentation(ctx, &Actor::testing_operator(), shown_in("card"))
        .await
        .expect("saved");
}

/// Undoing that first change takes the rendition in use away.
#[corlith_db::test]
async fn bz1_undoing_the_first_change_does_not_take_away_a_rendition_in_use(db: Db) {
    let app = built(db).await;
    let ctx = app.context();
    card(ctx).await;
    let root = account(ctx, "keeper", &[MEDIA_ADMINISTER, "audit.view"]).await;
    let principal = ctx.access.principal_for(Some(root.id)).await.expect("who");
    let by = actor(ctx, &root).await;
    // By hand it is refused.
    let refused = renditions::change(ctx, &by, Change::Remove(name("card"))).await;
    assert!(matches!(refused, Err(Error::Validation(_))), "{refused:?}");
    let record = last_change(ctx).await;
    let session = Actor::for_request(
        &principal,
        Origin::testing(Bearer::Session, true).with_session("0123456789abcdef".to_owned()),
        Source::Admin,
    );
    let invoker = Invoker::of(principal, session, Front::Api);
    let undone = undo::undo(ctx, &invoker, record.id).await;
    let held = names(ctx).await;
    let used = renditions::uses(ctx).await.expect("uses");
    assert!(
        undone.is_err() && held.contains(&"card".to_owned()),
        "the undo answered {undone:?}; the renditions are {held:?}, and `card` is named by {:?}",
        used.get("card")
    );
}

/// So does an import that takes the document away; then the site refuses its own export.
#[corlith_db::test]
async fn bz1_after_it_the_site_cannot_import_what_it_exports(db: Db) {
    let app = built(db).await;
    let ctx = app.context();
    card(ctx).await;
    let operator = Actor::testing_operator();
    let round_trip = || async {
        let dir = tempfile::tempdir().expect("dir");
        corlith_kernel::config_transfer::export_to_dir(ctx, &operator, dir.path())
            .await
            .expect("exported");
        let documents = Documents::from_dir(dir.path()).expect("documents");
        governance::import_config(ctx, &operator, documents, false).await
    };
    round_trip()
        .await
        .expect("before: what is exported is imported");
    let stored = ctx.config.get(DOCUMENT).await.expect("read");
    let dir = tempfile::tempdir().expect("dir");
    let taken_away = governance::import_config_in(
        ctx,
        &operator,
        Documents::from_dir(dir.path()).expect("documents"),
        false,
        &governance::ImportScope::Exactly(BTreeMap::from([(DOCUMENT.to_owned(), stored)])),
    )
    .await;
    let after = round_trip().await;
    assert!(
        taken_away.is_err() && after.is_ok(),
        "taking the document away answered {:?}; the export then imports as {after:?}",
        taken_away.map(|summary| summary.deleted)
    );
}

async fn keeper(ctx: &AppContext) -> Actor {
    let user = account(ctx, "keeper", &[MEDIA_ADMINISTER, MEDIA_UPLOAD]).await;
    actor(ctx, &user).await
}

/// The bounds hold for an import as for the form.
#[corlith_db::test]
async fn an_import_is_held_to_the_bounds_of_the_form(db: Db) {
    let app = built(db).await;
    let ctx = app.context();
    let one =
        |named: String, width: u32| serde_json::to_value(scaled(&named, width)).expect("value");
    let many: Vec<Value> = (0..=renditions::MAX_RENDITIONS)
        .map(|number| one(format!("r{number}"), 10))
        .collect();
    let mut long = one("long".to_owned(), 10);
    long["label"] = json!("x".repeat(renditions::MAX_LABEL_CHARS + 1));
    let mut busy = one("busy".to_owned(), 10);
    let step = busy["operations"][0].clone();
    busy["operations"] = json!(vec![step; corlith_media::rendition::MAX_OPERATIONS + 1]);
    let mut twice = vec![one("same".to_owned(), 10), one("same".to_owned(), 12)];
    let mut unknown = one("unknown".to_owned(), 10);
    unknown["run"] = json!("rm -rf");
    for (what, list) in [
        ("too many", many),
        (
            "too wide",
            vec![one(
                "wide".to_owned(),
                corlith_media::rendition::MAX_SIDE + 1,
            )],
        ),
        ("a long label", vec![long]),
        ("too many steps", vec![busy]),
        ("a name twice", std::mem::take(&mut twice)),
        ("an unknown member", vec![unknown]),
        ("no width", vec![one("none".to_owned(), 0)]),
    ] {
        let dir = tempfile::tempdir().expect("dir");
        std::fs::write(
            dir.path().join(format!("{DOCUMENT}.yml")),
            serde_yaml_ng::to_string(&json!({ "renditions": list })).expect("yaml"),
        )
        .expect("written");
        let refused = governance::import_config_in(
            ctx,
            &Actor::testing_operator(),
            Documents::from_dir(dir.path()).expect("documents"),
            false,
            &governance::ImportScope::Only([DOCUMENT.to_owned()].into()),
        )
        .await;
        assert!(refused.is_err(), "{what}: {refused:?}");
        assert_eq!(names(ctx).await, ["medium", "large"], "{what}");
    }
}

/// Who may not administer media changes nothing by an import or an undo either.
#[corlith_db::test]
async fn an_import_and_an_undo_need_the_permission_of_the_form(db: Db) {
    let app = built(db).await;
    let ctx = app.context();
    let keeper = keeper(ctx).await;
    renditions::change(ctx, &keeper, Change::Add(scaled("card", 4)))
        .await
        .expect("added");
    let record = last_change(ctx).await;
    let other = account(ctx, "reader", &["audit.view", MEDIA_UPLOAD]).await;
    let principal = ctx.access.principal_for(Some(other.id)).await.expect("who");
    let session = Actor::for_request(
        &principal,
        Origin::testing(Bearer::Session, true).with_session("0123456789abcdef".to_owned()),
        Source::Admin,
    );
    let invoker = Invoker::of(principal.clone(), session.clone(), Front::Api);
    let undone = undo::undo(ctx, &invoker, record.id).await;
    assert!(undone.is_err(), "{undone:?}");
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(
        dir.path().join(format!("{DOCUMENT}.yml")),
        serde_yaml_ng::to_string(&json!({ "renditions": [] })).expect("yaml"),
    )
    .expect("written");
    let refused = governance::import_config_in(
        ctx,
        &session,
        Documents::from_dir(dir.path()).expect("documents"),
        false,
        &governance::ImportScope::Only([DOCUMENT.to_owned()].into()),
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(names(ctx).await, ["medium", "large", "card"]);
}

/// BZ10: the page adds renditions up to the bound, and none beyond it; one that is there can still
/// be changed.
#[corlith_db::test]
async fn bz10_a_site_has_no_more_renditions_than_the_bound(db: Db) {
    let app = built(db).await;
    let ctx = app.context();
    let by = keeper(ctx).await;
    let there = names(ctx).await.len();
    for number in there..renditions::MAX_RENDITIONS {
        renditions::change(ctx, &by, Change::Add(scaled(&format!("r{number}"), 10)))
            .await
            .unwrap_or_else(|error| panic!("rendition {number}: {error:?}"));
    }
    assert_eq!(names(ctx).await.len(), renditions::MAX_RENDITIONS);
    let refused = renditions::change(ctx, &by, Change::Add(scaled("more", 10))).await;
    assert!(matches!(refused, Err(Error::Validation(_))), "{refused:?}");
    assert_eq!(names(ctx).await.len(), renditions::MAX_RENDITIONS);
    let last = format!("r{}", renditions::MAX_RENDITIONS - 1);
    renditions::change(ctx, &by, Change::Replace(scaled(&last, 20)))
        .await
        .expect("changed");
}

/// What the dry runs about renditions ask fills no cache: it is answered while somebody holds the
/// authority gate (as an import's dry run is, `thirty_ninth_review.rs`).
#[corlith_db::test]
async fn dry_runs_about_renditions_wait_for_no_gate(db: Db) {
    let app = built(db).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    // Read from the database next, not from the cache.
    renditions::change(ctx, &operator, Change::Add(scaled("card", 4)))
        .await
        .expect("added");
    let held = ctx
        .governance
        .lock()
        .await
        .expect("the gate held elsewhere");
    let asked = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let made = ctx.media.made_renditions(Some("card")).await?;
        let missing = ctx.media.build_renditions(ctx, Some("card"), false).await?;
        Ok::<_, Error>((made, missing.images))
    })
    .await;
    held.release().await.expect("released");
    let answered = asked.expect("they did not wait for the gate");
    assert_eq!(answered.expect("answered"), (0, 0));
}
