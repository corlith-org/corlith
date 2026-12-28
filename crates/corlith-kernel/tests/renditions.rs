//! The image renditions the administration keeps (`media.renditions`): who may change them,
//! what a change does to the files made already, what a presentation that names one holds up,
//! and undo and import under the same rules.

use std::collections::BTreeMap;

use corlith_auth::{NewRole, NewUser, User};
use corlith_core::{Error, Identifier, Permission};
use corlith_db::Db;
use corlith_display::document::{Component, LabelPlacement, Presentation};
use corlith_entity::{FieldDefinition, Subtype};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::config_transfer::Documents;
use corlith_kernel::governance::undo::{self};
use corlith_kernel::governance::{self, Actor, AuditQuery, Bearer, Origin, Source, audit_log};
use corlith_kernel::media::{MEDIA_ADMINISTER, MEDIA_UPLOAD, NewUpload};
use corlith_kernel::renditions::{self, Change, DOCUMENT};
use corlith_kernel::tools::{Front, Invoker};
use corlith_kernel::{App, AppBuilder, AppContext, Module};
use corlith_media::rendition::{ImageRendition, Operation};
use corlith_media::{FileRecord, Visibility};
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

/// A grey PNG of 16 × 8.
fn png() -> Vec<u8> {
    use std::io::Write;
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        let typed = [&kind[..], data].concat();
        let mut crc = flate2::Crc::new();
        crc.update(&typed);
        out.extend_from_slice(&u32::try_from(data.len()).expect("small").to_be_bytes());
        out.extend_from_slice(&typed);
        out.extend_from_slice(&crc.sum().to_be_bytes());
    }
    let mut rows = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    for _ in 0..8 {
        let mut row = vec![0_u8];
        row.extend(std::iter::repeat_n(0x80_u8, 16 * 3));
        rows.write_all(&row).expect("written");
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = [16_u32.to_be_bytes(), 8_u32.to_be_bytes()].concat();
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &rows.finish().expect("packed"));
    chunk(&mut out, b"IEND", &[]);
    out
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

async fn built(db: Db, media: Option<Value>) -> App {
    AppBuilder::testing(db)
        .module(AuditLog)
        .settings(|settings| {
            if let Some(media) = media {
                settings.media = serde_json::from_value(media).expect("media settings");
            }
        })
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

async fn keeper(ctx: &AppContext) -> Actor {
    let user = account(ctx, "keeper", &[MEDIA_ADMINISTER, MEDIA_UPLOAD]).await;
    actor(ctx, &user).await
}

async fn upload(ctx: &AppContext) -> FileRecord {
    let user = account(ctx, "uploader", &[MEDIA_UPLOAD]).await;
    let who = ctx.access.principal_for(Some(user.id)).await.expect("who");
    ctx.media
        .upload(
            ctx,
            &who,
            &Actor::principal(&who),
            None,
            NewUpload {
                filename: "a.png".to_owned(),
                declared_type: None,
                visibility: Visibility::Public,
            },
            png().as_slice(),
        )
        .await
        .expect("uploaded")
}

async fn run_jobs(ctx: &AppContext) {
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("jobs");
}

async fn names(ctx: &AppContext) -> Vec<String> {
    let held = ctx.media.renditions().await.expect("renditions");
    held.iter().map(|one| one.name.to_string()).collect()
}

async fn made(ctx: &AppContext, rendition: &str) -> u64 {
    ctx.media
        .files()
        .count_renditions(Some(rendition))
        .await
        .expect("counted")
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

#[corlith_db::test]
async fn renditions_are_added_changed_and_removed_by_who_administers_media(db: Db) {
    let app = built(db, None).await;
    let ctx = app.context();
    let uploader = account(ctx, "plain", &[MEDIA_UPLOAD]).await;
    let uploader = actor(ctx, &uploader).await;
    let refused = renditions::change(ctx, &uploader, Change::Add(scaled("card", 4))).await;
    assert!(
        matches!(refused, Err(Error::AccessDenied { .. })),
        "{refused:?}"
    );
    assert_eq!(names(ctx).await, ["medium", "large"], "a new site's");

    let keeper = keeper(ctx).await;
    renditions::change(ctx, &keeper, Change::Add(scaled("card", 4)))
        .await
        .expect("added");
    assert_eq!(names(ctx).await, ["medium", "large", "card"]);
    let twice = renditions::change(ctx, &keeper, Change::Add(scaled("card", 5))).await;
    assert!(matches!(twice, Err(Error::Validation(_))), "{twice:?}");
    let too_wide = renditions::change(ctx, &keeper, Change::Add(scaled("wide", 5000))).await;
    assert!(
        matches!(too_wide, Err(Error::Validation(_))),
        "{too_wide:?}"
    );

    // A picture uploaded now gets the new one; a change makes it anew and the old file goes.
    let file = upload(ctx).await;
    run_jobs(ctx).await;
    assert_eq!(made(ctx, "card").await, 1);
    let before = ctx.media.view_now(&file).await.expect("view");
    assert_eq!(before.rendition_sizes["card"], (4, 2));
    renditions::change(ctx, &keeper, Change::Replace(scaled("card", 8)))
        .await
        .expect("changed");
    assert_eq!(made(ctx, "card").await, 0, "the old file went");
    assert_eq!(made(ctx, "medium").await, 1, "the others stay");
    run_jobs(ctx).await;
    assert_eq!(made(ctx, "card").await, 1, "made anew");
    let after = ctx.media.view_now(&file).await.expect("view");
    assert_eq!(after.rendition_sizes["card"], (8, 4));
    assert_ne!(after.renditions["card"], before.renditions["card"]);

    renditions::change(ctx, &keeper, Change::Remove(name("card")))
        .await
        .expect("removed");
    assert_eq!(made(ctx, "card").await, 0);
    assert_eq!(names(ctx).await, ["medium", "large"]);
    let records = audit_log(
        ctx,
        &AuditQuery {
            action: Some("media.renditions.update".to_owned()),
            limit: 10,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit");
    assert_eq!(records.entries.len(), 3);
}

#[corlith_db::test]
async fn a_rendition_in_use_is_not_removed_and_the_refusal_says_where(db: Db) {
    let app = built(db, None).await;
    let ctx = app.context();
    albums(ctx).await;
    let keeper = keeper(ctx).await;
    renditions::change(ctx, &keeper, Change::Add(scaled("card", 4)))
        .await
        .expect("added");
    corlith_kernel::display::save_presentation(ctx, &Actor::testing_operator(), shown_in("card"))
        .await
        .expect("saved");
    let used = renditions::uses(ctx).await.expect("uses");
    assert_eq!(used["card"].len(), 1);
    assert_eq!(used["card"][0].subtype, "album");

    let refused = renditions::change(ctx, &keeper, Change::Remove(name("card"))).await;
    let Err(Error::Validation(errors)) = refused else {
        panic!("{refused:?}");
    };
    let told = errors.to_string();
    assert!(told.contains("content.album: full (cover)"), "{told}");
    assert_eq!(names(ctx).await, ["medium", "large", "card"]);

    // An import that would drop it is refused too, unless it brings the presentation along.
    let without = json!({ "renditions": [] });
    let documents = |entries: &[(&str, Value)]| {
        let dir = tempfile::tempdir().expect("dir");
        for (document, value) in entries {
            std::fs::write(
                dir.path().join(format!("{document}.yml")),
                serde_yaml_ng::to_string(value).expect("yaml"),
            )
            .expect("written");
        }
        Documents::from_dir(dir.path()).expect("documents")
    };
    let operator = Actor::testing_operator();
    let dropped = documents(&[(DOCUMENT, without)]);
    let refused = governance::import_config_in(
        ctx,
        &operator,
        dropped,
        false,
        &governance::ImportScope::Only([DOCUMENT.to_owned()].into()),
    )
    .await;
    assert!(matches!(refused, Err(Error::Validation(_))), "{refused:?}");
    assert_eq!(names(ctx).await, ["medium", "large", "card"]);

    // An import may bring a rendition together with the presentation that names it.
    let mut presentation = serde_json::to_value(shown_in("brought")).expect("value");
    presentation["name"] = json!("full");
    let brought = serde_json::to_value(renditions::Renditions {
        renditions: vec![scaled("brought", 6)],
    })
    .expect("value");
    let document = "presentation.content.album.full";
    let together = documents(&[(DOCUMENT, brought), (document, presentation)]);
    governance::import_config_in(
        ctx,
        &operator,
        together,
        false,
        &governance::ImportScope::Only([DOCUMENT.to_owned(), document.to_owned()].into()),
    )
    .await
    .expect("imports both");
    assert_eq!(names(ctx).await, ["brought"]);
}

#[corlith_db::test]
async fn undoing_a_change_puts_the_renditions_back_and_removes_the_files(db: Db) {
    let app = built(db, None).await;
    let ctx = app.context();
    let root = account(ctx, "keeper", &[MEDIA_ADMINISTER, "audit.view"]).await;
    let principal = ctx.access.principal_for(Some(root.id)).await.expect("who");
    let by = actor(ctx, &root).await;
    let file = upload(ctx).await;
    renditions::change(ctx, &by, Change::Add(scaled("card", 4)))
        .await
        .expect("added");
    run_jobs(ctx).await;
    assert_eq!(made(ctx, "card").await, 1);
    let record = audit_log(
        ctx,
        &AuditQuery {
            action: Some("media.renditions.update".to_owned()),
            limit: 1,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit")
    .entries
    .into_iter()
    .next()
    .expect("a record");
    let session = Actor::for_request(
        &principal,
        Origin::testing(Bearer::Session, true).with_session("0123456789abcdef".to_owned()),
        Source::Admin,
    );
    let invoker = Invoker::of(principal, session, Front::Api);
    undo::undo(ctx, &invoker, record.id).await.expect("undone");
    assert_eq!(names(ctx).await, ["medium", "large"]);
    assert_eq!(made(ctx, "card").await, 0);
    assert!(
        ctx.media
            .view_now(&file)
            .await
            .expect("view")
            .renditions
            .len()
            == 2
    );
}

#[corlith_db::test]
async fn renditions_of_the_settings_file_are_not_changed_here(db: Db) {
    let media = json!({ "renditions": [{ "name": "thumb", "operations": [{ "op": "scale", "width": 4 }] }] });
    let app = built(db, Some(media)).await;
    let ctx = app.context();
    let keeper = keeper(ctx).await;
    let refused = renditions::change(ctx, &keeper, Change::Add(scaled("card", 4))).await;
    assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
    // A stored document, however it came there, does not take their place.
    ctx.config
        .set(DOCUMENT, &json!({ "renditions": [] }))
        .await
        .expect("set");
    assert_eq!(names(ctx).await, ["thumb"]);
}

/// What a presenter or an input says is wrong with settings.
type Check = Box<dyn Fn(&Value) -> Vec<String>>;

/// Every built-in presenter and input describes exactly the settings its check takes, with the
/// bounds and choices the check holds to.
#[corlith_db::test]
async fn every_setting_of_every_built_in_presenter_and_input_is_described(db: Db) {
    use corlith_display::SettingsContext;
    use corlith_display::settings::{Setting, SettingKind};

    let app = built(db, None).await;
    let registry = app.context().display.registry().clone();
    let context = SettingsContext {
        image_renditions: ["card".to_owned()].into(),
    };
    let presenters = registry.presenter_choices().into_iter().map(|choice| {
        let presenter = registry.presenter(&choice.name).expect("registered");
        let check: Check = {
            let presenter = presenter.clone();
            let context = context.clone();
            Box::new(move |settings| {
                presenter
                    .validate_settings(settings, &context)
                    .iter()
                    .map(corlith_core::Text::current)
                    .collect()
            })
        };
        (choice.name, presenter.settings(), check)
    });
    let inputs = registry.input_choices().into_iter().map(|choice| {
        let input = registry.input(&choice.name).expect("registered");
        let check: Check = {
            let input = input.clone();
            let context = context.clone();
            Box::new(move |settings| {
                input
                    .validate_settings(settings, &context)
                    .iter()
                    .map(corlith_core::Text::current)
                    .collect()
            })
        };
        (choice.name, input.settings(), check)
    });
    let all: Vec<_> = presenters.chain(inputs).collect();
    assert!(all.len() > 20, "{}", all.len());
    for (name, described, check) in all {
        let described: Vec<Setting> =
            described.unwrap_or_else(|| panic!("{name} describes nothing"));
        // The check names the keys it takes when given one it does not.
        let refusal = check(&json!({ "zz_probe": null })).join(" ");
        assert!(!refusal.is_empty(), "{name} takes any key");
        let taken: Vec<&str> = refusal
            .split_once("expected")
            .map_or("", |(_, rest)| rest)
            .split('`')
            .skip(1)
            .step_by(2)
            .collect();
        let mut taken = taken;
        taken.sort_unstable();
        let mut told: Vec<&str> = described.iter().map(|setting| setting.name).collect();
        told.sort_unstable();
        assert_eq!(told, taken, "{name}: {refusal}");
        for setting in described {
            let key = setting.name;
            let takes = |value: Value| check(&json!({ key: value })).is_empty();
            match setting.kind {
                SettingKind::Integer { min, max, default } => {
                    assert!(takes(json!(min)) && takes(json!(max)), "{name}.{key}");
                    assert!(min == 0 || !takes(json!(min - 1)), "{name}.{key} below");
                    assert!(!takes(json!(max + 1)), "{name}.{key} above");
                    assert!(default.is_none_or(|d| takes(json!(d))), "{name}.{key}");
                }
                SettingKind::Text { max, default } => {
                    assert!(takes(json!("a".repeat(max))), "{name}.{key}");
                    assert!(!takes(json!("a".repeat(max + 1))), "{name}.{key} longer");
                    assert!(takes(json!(default)), "{name}.{key}");
                }
                SettingKind::Choice { choices, default } => {
                    assert!(choices.iter().any(|(value, _)| *value == default));
                    for (value, _) in choices {
                        assert!(takes(json!(value)), "{name}.{key} {value}");
                    }
                    assert!(!takes(json!("zz_probe")), "{name}.{key}");
                }
                SettingKind::Boolean { .. } => {
                    assert!(takes(json!(true)) && takes(json!(false)), "{name}.{key}");
                    assert!(!takes(json!("zz_probe")), "{name}.{key}");
                }
                SettingKind::ImageRendition => {
                    assert!(takes(json!("card")), "{name}.{key}");
                    assert!(!takes(json!("zz_probe")), "{name}.{key}");
                }
            }
        }
    }
}
