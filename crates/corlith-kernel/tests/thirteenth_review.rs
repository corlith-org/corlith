//! Exploit tests for the thirteenth security review, kernel side, on every backend. Each test
//! failed against the code the review read and passes with its fix.
//!
//! The invariant behind D1, D2, D3, D5 and D23: a translation is visible, editable, listable
//! and completed with shared values only where its original is, for the same principal.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};

use corlith_auth::{NewRole, NewUser, Principal, User};
use corlith_core::{Error, Identifier, Settings, handler_fn};
use corlith_db::Db;
use corlith_db::Timestamp;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::{
    Condition, Entity, EntityQuery, FieldDefinition, FieldRestriction, Quantifier, Restriction,
    RevisionMeta, Subtype,
};
use corlith_kernel::editorial::schedule::{self, Action};
use corlith_kernel::editorial::{PUBLISHING_SCHEDULE, SCHEDULES};
use corlith_kernel::governance::{self, Actor, in_a_request_for_tests};
use corlith_kernel::language::translation;
use corlith_kernel::language::{self, Direction, Language, LanguageSettings};
use corlith_kernel::media::{MEDIA_UPLOAD, NewUpload};
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit, Operation, Target};
use corlith_media::{FileRecord, Visibility};
use serde_json::{Map, Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";
const CLIENT: IpAddr = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9));

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

// -- images, built by hand ------------------------------------------------------------------

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffff_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&u32::try_from(data.len()).expect("small").to_be_bytes());
    let mut typed = kind.to_vec();
    typed.extend_from_slice(data);
    out.extend_from_slice(&typed);
    out.extend_from_slice(&crc32(&typed).to_be_bytes());
}

/// A grey RGB PNG of 2 × 2.
fn png() -> Vec<u8> {
    use std::io::Write;
    let mut raw = Vec::new();
    for _ in 0..2 {
        raw.push(0);
        raw.extend(std::iter::repeat_n(0x80_u8, 6));
    }
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    zlib.write_all(&raw).expect("compressed");
    let idat = zlib.finish().expect("compressed");
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&2_u32.to_be_bytes());
    ihdr.extend_from_slice(&2_u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}

// -- the site -------------------------------------------------------------------------------

fn site_settings(settings: &mut Settings) {
    settings.media = serde_json::from_value(json!({
        "upload": { "max_bytes": 64 * 1024, "allowed_types": ["image/png"] },
    }))
    .expect("media settings");
}

async fn app(db: Db) -> App {
    AppBuilder::testing(db)
        .settings(site_settings)
        .build()
        .await
        .expect("builds")
}

fn language_of(code: &str, name: &str) -> Language {
    Language {
        code: code.into(),
        name: name.into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    }
}

/// English (the site language), French and German.
fn languages() -> LanguageSettings {
    let mut settings = LanguageSettings::default();
    settings.languages.push(language_of("fr", "Français"));
    settings.languages.push(language_of("de", "Deutsch"));
    settings
}

async fn configure(ctx: &AppContext) {
    language::save_settings(ctx, &Actor::testing_operator(), languages())
        .await
        .expect("languages saved");
}

async fn role(ctx: &AppContext, name: &str, permissions: &[&str]) {
    governance::create_role(
        ctx,
        &Actor::testing_operator(),
        NewRole {
            name: name.to_owned(),
            label: name.to_owned(),
            position: 0,
            is_admin: false,
        },
    )
    .await
    .expect("role");
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            name,
            permissions.iter().copied(),
        )
        .await
        .expect("grants");
}

async fn user(ctx: &AppContext, username: &str, roles: &[&str]) -> User {
    let user = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new(username, format!("{username}@example.com"), PASSWORD),
        )
        .await
        .expect("user");
    ctx.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            user.id,
            roles.iter().copied(),
        )
        .await
        .expect("roles");
    user
}

async fn principal(ctx: &AppContext, user: Option<&User>) -> Principal {
    ctx.access
        .principal_for(user.map(|user| user.id))
        .await
        .expect("principal")
}

async fn anonymous(ctx: &AppContext) -> Principal {
    principal(ctx, None).await
}

/// `story`: per-language `summary`; shared `code`, `image`, `scan` and `seo`.
async fn stories(ctx: &AppContext) -> Subtype {
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("story"), "Story")
                .with_field(
                    FieldDefinition::new(name("summary"), "Summary", name("text"))
                        .per_language(true),
                )
                .with_field(FieldDefinition::new(name("code"), "Code", name("text")))
                .with_field(FieldDefinition::new(name("image"), "Image", name("image")))
                .with_field(FieldDefinition::new(name("scan"), "Scan", name("image")))
                .with_field(FieldDefinition::new(name("seo"), "SEO notes", name("text"))),
        )
        .await
        .expect("subtype")
}

/// Edits any story, sees everything, uploads, schedules.
async fn editor(ctx: &AppContext, username: &str) -> Principal {
    if ctx.roles.get("editor").await.is_err() {
        role(
            ctx,
            "editor",
            &[
                "content.story.create",
                "content.story.edit_any",
                "content.story.delete_any",
                "content.view_published",
                "content.view_unpublished",
                MEDIA_UPLOAD,
                PUBLISHING_SCHEDULE,
            ],
        )
        .await;
    }
    principal(ctx, Some(&user(ctx, username, &["editor"]).await)).await
}

/// Translates any story into French; sees published content only.
async fn translator(ctx: &AppContext, username: &str) -> Principal {
    if ctx.roles.get("translator_fr").await.is_err() {
        role(
            ctx,
            "translator_fr",
            &[
                "content.story.translate_any",
                "language.fr.translate",
                "content.view_published",
            ],
        )
        .await;
    }
    principal(ctx, Some(&user(ctx, username, &["translator_fr"]).await)).await
}

/// Translates any story into French and sees unpublished content, but edits nothing.
async fn insider_translator(ctx: &AppContext, username: &str) -> Principal {
    if ctx.roles.get("insider_fr").await.is_err() {
        role(
            ctx,
            "insider_fr",
            &[
                "content.story.translate_any",
                "language.fr.translate",
                "content.view_published",
                "content.view_unpublished",
            ],
        )
        .await;
    }
    principal(ctx, Some(&user(ctx, username, &["insider_fr"]).await)).await
}

async fn administrator(ctx: &AppContext, username: &str) -> Principal {
    principal(ctx, Some(&user(ctx, username, &["administrator"]).await)).await
}

fn fields(value: Value) -> Map<String, Value> {
    let Value::Object(map) = value else {
        panic!("fields must be an object")
    };
    map
}

fn edit(title: &str, published: bool, value: Value) -> EntityEdit {
    EntityEdit {
        title: title.to_owned(),
        published,
        fields: fields(value),
    }
}

fn refused_on<T: std::fmt::Debug>(result: &Result<T, Error>, field: &str) -> bool {
    matches!(result, Err(Error::Validation(errors)) if !errors.get(field).is_empty())
}

async fn story(ctx: &AppContext, who: &Principal, published: bool, value: Value) -> Entity {
    ctx.entity_access
        .create(
            who,
            name("content"),
            name("story"),
            edit("Original", published, value),
        )
        .await
        .expect("story")
}

async fn set_published(ctx: &AppContext, who: &Principal, id: Uuid, published: bool) -> Entity {
    let current = ctx.entities.get_raw(id).await.expect("item");
    ctx.entity_access
        .update(
            who,
            id,
            current.revision_id,
            EntityEdit {
                title: current.title.clone(),
                published,
                fields: current.fields.clone(),
            },
        )
        .await
        .expect("saved")
}

async fn views(ctx: &AppContext, who: &Principal, entity: &Entity) -> bool {
    ctx.entity_access
        .allows(who, Operation::View, &Target::entity(entity))
        .await
        .expect("decided")
}

/// The French rows (translations) `who` may list.
async fn listed_french(ctx: &AppContext, who: &Principal) -> Vec<Uuid> {
    ctx.entity_access
        .query(
            who,
            EntityQuery::new(name("content"))
                .every_row()
                .languages(["fr".to_owned()]),
        )
        .await
        .expect("listed")
        .items
        .into_iter()
        .map(|item| item.id)
        .collect()
}

async fn upload(ctx: &AppContext, who: &Principal, visibility: Visibility) -> FileRecord {
    ctx.media
        .upload(
            ctx,
            who,
            &Actor::principal(who),
            Some(CLIENT),
            NewUpload {
                filename: "picture.png".to_owned(),
                declared_type: None,
                visibility,
            },
            png().as_slice(),
        )
        .await
        .expect("uploaded")
}

fn soon() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now() + chrono::TimeDelta::hours(1)
}

async fn make_due(ctx: &AppContext) {
    ctx.db
        .execute(
            &Query::update()
                .table(SCHEDULES)
                .value(
                    "run_at",
                    Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::minutes(5)),
                )
                .and_where(Expr::col("state").eq("pending"))
                .to_owned(),
        )
        .await
        .expect("due");
}

async fn state_of(ctx: &AppContext, id: Uuid) -> String {
    let (state,): (String,) = ctx
        .db
        .fetch_one(
            &Query::select()
                .column("state")
                .from(SCHEDULES)
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await
        .expect("schedule");
    state
}

// -- D1 -------------------------------------------------------------------------------------

/// D1 (A): unpublishing an original left its published translations live — rendered with the
/// original's shared values, listed, and advertised — and their pending publish schedules ran.
#[corlith_db::test]
async fn d1_unpublished_original_hides_its_published_translations(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    let ed = editor(ctx, "eddie").await;
    let anon = anonymous(ctx).await;
    let x = story(ctx, &ed, true, json!({ "code": "SECRET" })).await;
    let fr = translation::add(
        ctx,
        &ed,
        x.id,
        "fr",
        None,
        edit("FR", true, json!({ "summary": "Résumé" })),
    )
    .await
    .expect("translated");
    let de = translation::add(ctx, &ed, x.id, "de", None, edit("DE", false, json!({})))
        .await
        .expect("translated");
    let pending = schedule::set(
        ctx,
        &ed,
        &Actor::principal(&ed),
        &name("content"),
        de.id,
        Action::Publish,
        Some(soon()),
        Some(de.revision_id),
    )
    .await
    .expect("set")
    .expect("a schedule");
    assert!(
        views(ctx, &anon, &fr).await,
        "published while the original is"
    );

    let x = set_published(ctx, &ed, x.id, false).await;
    assert!(
        translation::shown(ctx, &anon, &x, Some("fr"))
            .await
            .expect("shown")
            .is_none(),
        "D1: the French version of an unpublished item is still shown"
    );
    assert!(
        !views(ctx, &anon, &fr).await,
        "D1: a translation of an unpublished original is viewable"
    );
    assert!(
        !listed_french(ctx, &anon).await.contains(&fr.id),
        "D1: a translation of an unpublished original is listed (sitemap)"
    );
    assert!(
        translation::translation_page(ctx, &anon, fr.id)
            .await
            .is_err(),
        "D1: the translation's own id still leads to its page"
    );
    assert_eq!(
        state_of(ctx, pending.id).await,
        "cancelled",
        "D1: unpublishing an original left a translation's publish schedule pending"
    );
    // Published again: the translation is back, under the same rules.
    let x = set_published(ctx, &ed, x.id, true).await;
    assert!(
        translation::shown(ctx, &anon, &x, Some("fr"))
            .await
            .expect("shown")
            .is_some_and(|shown| shown.language == "fr")
    );
    // Deleting the original takes its translations with it.
    ctx.entity_access.delete(&ed, x.id).await.expect("deleted");
    assert!(matches!(
        ctx.entities.get_raw(fr.id).await,
        Err(Error::NotFound(_))
    ));
}

/// D1 (B): a translator without edit rights on an unpublished original published its shared
/// values by publishing a translation of it.
#[corlith_db::test]
async fn d1_translator_cannot_publish_shared_values_of_an_unpublished_original(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    let ed = editor(ctx, "eddie").await;
    let tom = insider_translator(ctx, "tom").await;
    let outsider = translator(ctx, "otto").await;
    let anon = anonymous(ctx).await;
    let x = story(ctx, &ed, false, json!({ "code": "EMBARGOED" })).await;
    let stub = translation::add(ctx, &ed, x.id, "fr", None, edit("FR", false, json!({})))
        .await
        .expect("stub");

    let published = translation::save(
        ctx,
        &tom,
        stub.id,
        stub.revision_id,
        edit("FR", true, json!({ "summary": "Traduit" })),
        false,
    )
    .await;
    assert!(
        published.is_err(),
        "D1: a translator published a translation of an unpublished original: {published:?}"
    );
    // Adding a published one is refused the same way.
    let other = story(ctx, &ed, false, json!({ "code": "EMBARGOED" })).await;
    let added =
        translation::add(ctx, &tom, other.id, "fr", None, edit("FR", true, json!({}))).await;
    assert!(added.is_err(), "{added:?}");
    // The work itself, unpublished, is the translator's to do.
    let saved = translation::save(
        ctx,
        &tom,
        stub.id,
        stub.revision_id,
        edit("FR", false, json!({ "summary": "Traduit" })),
        false,
    )
    .await
    .expect("an unpublished translation is saved");
    // A translator who may not see the original may not touch its translation at all.
    let refused = translation::save(
        ctx,
        &outsider,
        saved.id,
        saved.revision_id,
        edit("FR", false, json!({})),
        false,
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    let x = ctx.entities.get_raw(x.id).await.expect("original");
    assert!(
        translation::shown(ctx, &anon, &x, Some("fr"))
            .await
            .expect("shown")
            .is_none()
    );
    // Whoever may edit the original publishes its translation (it shows once the original
    // is published).
    translation::save(
        ctx,
        &ed,
        saved.id,
        saved.revision_id,
        edit("FR", true, json!({ "summary": "Traduit" })),
        false,
    )
    .await
    .expect("the editor publishes it");
    assert!(
        translation::shown(ctx, &anon, &x, Some("fr"))
            .await
            .expect("shown")
            .is_none(),
        "still hidden behind the unpublished original"
    );
}

// -- D2 -------------------------------------------------------------------------------------

/// D2: access hooks and query restrictions decided on the translation row, which has its own
/// id and no shared values, so a module hiding an original did not hide its translations.
#[corlith_db::test]
async fn d2_a_hook_denying_the_original_denies_its_translations(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    let ed = editor(ctx, "eddie").await;
    let anon = anonymous(ctx).await;
    let embargoed: Arc<Mutex<Option<Uuid>>> = Arc::new(Mutex::new(None));
    let seen: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    {
        let (embargoed, seen) = (Arc::clone(&embargoed), Arc::clone(&seen));
        ctx.hooks.register(
            "entity.access",
            "embargo",
            0,
            handler_fn(move |payload: Value| {
                let (embargoed, seen) = (Arc::clone(&embargoed), Arc::clone(&seen));
                async move {
                    seen.lock().expect("lock").push(payload.clone());
                    let denied = *embargoed.lock().expect("lock");
                    let id = payload["entity"]["id"]
                        .as_str()
                        .and_then(|id| Uuid::parse_str(id).ok());
                    Ok(if id.is_some() && id == denied {
                        json!({ "allowed": false })
                    } else {
                        json!({})
                    })
                }
            }),
        );
    }
    // Staff-only items (hidden from visitors who are not signed in), by a shared field,
    // through `restrict_query`.
    ctx.hooks.register(
        "entity.restrict_query",
        "audience",
        0,
        handler_fn(|payload: Value| async move {
            if payload["context"]["account"] != Value::Null {
                return Ok(json!({ "restrictions": [] }));
            }
            let staff = Restriction::Field(FieldRestriction {
                name: Identifier::new("code").expect("name"),
                quantifier: Quantifier::Any,
                condition: Condition::Eq(json!("staff")),
            });
            Ok(json!({ "restrictions": [Restriction::Not(Box::new(staff))] }))
        }),
    );

    let x = story(ctx, &ed, true, json!({ "code": "public" })).await;
    let fr = translation::add(ctx, &ed, x.id, "fr", None, edit("FR", true, json!({})))
        .await
        .expect("translated");
    assert!(views(ctx, &anon, &fr).await, "nothing denies it yet");
    *embargoed.lock().expect("lock") = Some(x.id);
    assert!(!views(ctx, &anon, &x).await, "the hook denies the original");
    assert!(
        !views(ctx, &anon, &fr).await,
        "D2: a hook denying the original did not deny its translation"
    );
    let x = ctx.entities.get_raw(x.id).await.expect("x");
    assert!(
        translation::shown(ctx, &anon, &x, Some("fr"))
            .await
            .expect("shown")
            .is_none()
    );
    // The hooks were told which item a translation is a version of.
    assert!(
        seen.lock().expect("lock").iter().any(|payload| {
            payload["entity"]["id"] == json!(fr.id)
                && payload["original"]["id"] == json!(x.id)
                && payload["entity"]["language"] == json!("fr")
        }),
        "the hook payload of a translation names its original"
    );
    *embargoed.lock().expect("lock") = None;

    let staff = story(ctx, &ed, true, json!({ "code": "staff" })).await;
    let staff_fr = translation::add(ctx, &ed, staff.id, "fr", None, edit("FR", true, json!({})))
        .await
        .expect("translated");
    assert!(!views(ctx, &anon, &staff).await);
    assert!(
        !views(ctx, &anon, &staff_fr).await,
        "D2: a restriction on a shared value did not reach the translation"
    );
    assert!(
        !listed_french(ctx, &anon).await.contains(&staff_fr.id),
        "D2: the translation of a restricted original is listed"
    );
    assert!(listed_french(ctx, &anon).await.contains(&fr.id));
    let staff = ctx.entities.get_raw(staff.id).await.expect("staff");
    assert!(
        translation::shown(ctx, &anon, &staff, Some("fr"))
            .await
            .expect("shown")
            .is_none()
    );
}

// -- D3 -------------------------------------------------------------------------------------

/// D3: a translator's view right on translations exposed an unpublished original's shared
/// values, and the visibility of shared fields was decided on the translation.
#[corlith_db::test]
async fn d3_a_translator_never_sees_an_unpublished_originals_shared_values(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    let ed = editor(ctx, "eddie").await;
    let tom = translator(ctx, "tom").await;
    let x = story(ctx, &ed, false, json!({ "code": "SECRET" })).await;
    let stub = translation::add(ctx, &ed, x.id, "fr", None, edit("FR", false, json!({})))
        .await
        .expect("stub");
    assert!(
        !views(ctx, &tom, &stub).await,
        "D3: a translator sees a translation of an original they may not see"
    );
    assert!(
        translation::shown(ctx, &tom, &x, Some("fr"))
            .await
            .expect("shown")
            .is_none(),
        "D3: a translator was shown an unpublished original's shared values"
    );
    assert!(!listed_french(ctx, &tom).await.contains(&stub.id));
    // The preview of the translation (its working copy) is completed through the same gate.
    assert!(
        translation::completed(ctx, &tom, &stub, &stub)
            .await
            .expect("completed")
            .is_none(),
        "D3: a preview would fill in an unpublished original's shared values"
    );

    // Field access on shared values is decided on the original: a hook hiding `code` of this
    // one item hides it in every language.
    let confidential = story(ctx, &ed, true, json!({ "code": "INTERNAL", "seo": "s" })).await;
    let fr = translation::add(
        ctx,
        &ed,
        confidential.id,
        "fr",
        None,
        edit("FR", true, json!({})),
    )
    .await
    .expect("translated");
    let hidden_on = confidential.id;
    ctx.hooks.register(
        "entity.content.view_fields",
        "confidential",
        0,
        handler_fn(move |payload: Value| async move {
            Ok(if payload["entity"]["id"] == json!(hidden_on) {
                json!({ "hidden": ["code"] })
            } else {
                json!({ "hidden": [] })
            })
        }),
    );
    let shown = translation::shown(ctx, &tom, &confidential, Some("fr"))
        .await
        .expect("shown")
        .expect("visible");
    assert_eq!(shown.language, "fr");
    assert!(
        !shown.fields.contains_key("code"),
        "D3: a shared field hidden on the original was shown through its translation"
    );
    assert_eq!(shown.fields.get("seo"), Some(&json!("s")));
    let _ = fr;
}

// -- D5 -------------------------------------------------------------------------------------

/// D5: adding (and editing) a translation ignored the original's own per-item Update hooks: a
/// locked item got a new published language version.
#[corlith_db::test]
async fn d5_a_locked_original_cannot_be_translated(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    let ed = editor(ctx, "eddie").await;
    let tom = translator(ctx, "tom").await;
    let x = story(ctx, &ed, true, json!({})).await;
    let de = translation::add(ctx, &ed, x.id, "de", None, edit("DE", true, json!({})))
        .await
        .expect("translated before the hold");
    let held = x.id;
    ctx.hooks.register(
        "entity.access",
        "legal_hold",
        0,
        handler_fn(move |payload: Value| async move {
            let on_hold =
                payload["entity"]["id"] == json!(held) || payload["original"]["id"] == json!(held);
            Ok(if payload["operation"] != json!("view") && on_hold {
                json!({ "allowed": false })
            } else {
                json!({})
            })
        }),
    );
    for who in [&tom, &ed] {
        let added = translation::add(ctx, who, x.id, "fr", None, edit("FR", true, json!({}))).await;
        assert!(
            matches!(added, Err(Error::AccessDenied(_))),
            "D5: a held item was translated: {added:?}"
        );
    }
    let changed = translation::save(
        ctx,
        &ed,
        de.id,
        de.revision_id,
        edit("DE!", true, json!({})),
        false,
    )
    .await;
    assert!(changed.is_err(), "{changed:?}");
}

/// D5, decided on the original alone: a hook that knows only the original's id still holds
/// its translations (the hook is asked about the original for every change of a version).
#[corlith_db::test]
async fn d5_an_update_hook_on_the_original_is_asked_for_its_versions(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    let ed = editor(ctx, "eddie").await;
    let tom = translator(ctx, "tom").await;
    let x = story(ctx, &ed, true, json!({})).await;
    let fr = translation::add(ctx, &tom, x.id, "fr", None, edit("FR", true, json!({})))
        .await
        .expect("translated before the hold");
    let held = x.id;
    ctx.hooks.register(
        "entity.access",
        "lock",
        0,
        handler_fn(move |payload: Value| async move {
            Ok(
                if payload["operation"] == json!("update") && payload["entity"]["id"] == json!(held)
                {
                    json!({ "allowed": false })
                } else {
                    json!({})
                },
            )
        }),
    );
    let added = translation::add(ctx, &tom, x.id, "de", None, edit("DE", true, json!({}))).await;
    assert!(matches!(added, Err(Error::AccessDenied(_))), "{added:?}");
    let changed = translation::save(
        ctx,
        &tom,
        fr.id,
        fr.revision_id,
        edit("FR!", true, json!({})),
        false,
    )
    .await;
    assert!(
        changed.is_err(),
        "D5: a locked item's translation was changed"
    );
    let deleted = ctx.entity_access.delete(&tom, fr.id).await;
    assert!(
        deleted.is_err(),
        "D5: a locked item's translation was deleted"
    );
}

// -- D23 ------------------------------------------------------------------------------------

/// D23: "own" on a translation was decided by the owner copied at creation, so the original's
/// former owner kept their own-rights on every translation.
#[corlith_db::test]
async fn d23_own_rights_on_a_translation_follow_the_originals_owner(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    role(
        ctx,
        "own_fr",
        &[
            "content.story.create",
            "content.story.edit_own",
            "content.story.translate_own",
            "language.fr.translate",
            "content.view_published",
        ],
    )
    .await;
    let alice = principal(ctx, Some(&user(ctx, "alice", &["own_fr"]).await)).await;
    let bob = user(ctx, "bob", &["own_fr"]).await;
    let x = story(ctx, &alice, true, json!({})).await;
    let fr = translation::add(ctx, &alice, x.id, "fr", None, edit("FR", true, json!({})))
        .await
        .expect("translated");
    // The item changes hands (a plugin, an import).
    ctx.entities
        .edit(
            x.id,
            x.revision_id,
            RevisionMeta::new(None, "handed over"),
            move |data| {
                data.owner_id = Some(bob.id);
                Ok(())
            },
        )
        .await
        .expect("owner changed");
    let changed = translation::save(
        ctx,
        &alice,
        fr.id,
        fr.revision_id,
        edit("FR!", true, json!({})),
        false,
    )
    .await;
    assert!(
        changed.is_err(),
        "D23: the former owner still edits the translation"
    );
    let deleted = ctx.entity_access.delete(&alice, fr.id).await;
    assert!(deleted.is_err(), "D23: the former owner deletes it");
}

// -- D7 -------------------------------------------------------------------------------------

/// D7: the writer rule's "already referenced" exemption covered hidden fields, so an editor
/// could move a private file from a field hidden from them into a visible one (bypassing C4).
#[corlith_db::test]
async fn d7_a_hidden_fields_file_cannot_be_moved_into_a_visible_field(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    ctx.hooks.register(
        "entity.content.view_fields",
        "probe",
        0,
        handler_fn(|payload: Value| async move {
            Ok(if payload["context"]["admin"] == json!(true) {
                json!({ "hidden": [] })
            } else {
                json!({ "hidden": ["scan"] })
            })
        }),
    );
    let admin = administrator(ctx, "harriet").await;
    let ed = editor(ctx, "eddie").await;
    let f = upload(ctx, &admin, Visibility::Private).await;
    let item = ctx
        .entity_access
        .create(
            &admin,
            name("content"),
            name("story"),
            edit(
                "S",
                true,
                json!({ "scan": { "file_id": f.id, "alt": "A scan" } }),
            ),
        )
        .await
        .expect("story");
    let moved = ctx
        .entity_access
        .update(
            &ed,
            item.id,
            item.revision_id,
            edit(
                "S",
                true,
                json!({ "image": { "file_id": f.id, "alt": "A scan" } }),
            ),
        )
        .await;
    assert!(
        refused_on(&moved, "fields.image"),
        "D7: a hidden field's file was moved into a visible field: {moved:?}"
    );
    assert!(
        !ctx.media
            .may_view(ctx, &anonymous(ctx).await, &f)
            .await
            .expect("decided"),
        "D7: the private file is served to visitors"
    );
    // The administrator, who sees both fields, may.
    ctx.entity_access
        .update(
            &admin,
            item.id,
            item.revision_id,
            edit(
                "S",
                true,
                json!({ "scan": { "file_id": f.id, "alt": "A scan" }, "image": { "file_id": f.id, "alt": "A scan" } }),
            ),
        )
        .await
        .expect("an administrator moves it");
    // A file the editor's visible field already holds stays usable there.
    let again = ctx.entities.get_raw(item.id).await.expect("item");
    ctx.entity_access
        .update(
            &ed,
            item.id,
            again.revision_id,
            edit(
                "S again",
                true,
                json!({ "image": { "file_id": f.id, "alt": "A scan" } }),
            ),
        )
        .await
        .expect("kept in the same visible field");
}

// -- D11, D12, D13 ----------------------------------------------------------------------------

/// D11: a schedule bound to the revision current when the request arrived, not to the one its
/// author saw.
#[corlith_db::test]
async fn d11_a_schedule_binds_to_the_revision_its_author_saw(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let alice = editor(ctx, "alice").await;
    let bob = editor(ctx, "bob").await;
    let item = story(ctx, &alice, false, json!({})).await;
    let seen = item.revision_id;
    let bobs = set_published(ctx, &bob, item.id, false).await;
    let refused = schedule::set(
        ctx,
        &alice,
        &Actor::principal(&alice),
        &name("content"),
        item.id,
        Action::Publish,
        Some(soon()),
        Some(seen),
    )
    .await;
    assert!(
        refused_on(&refused, "revision_id"),
        "D11: a schedule was bound to a revision its author never saw: {refused:?}"
    );
    let pending = schedule::pending_for(ctx, item.id).await.expect("pending");
    assert!(pending.is_empty(), "{pending:?}");
    // A publish schedule needs the revision; one that matches binds to it.
    let missing = schedule::set(
        ctx,
        &alice,
        &Actor::principal(&alice),
        &name("content"),
        item.id,
        Action::Publish,
        Some(soon()),
        None,
    )
    .await;
    assert!(refused_on(&missing, "revision_id"), "{missing:?}");
    let set = schedule::set(
        ctx,
        &alice,
        &Actor::principal(&alice),
        &name("content"),
        item.id,
        Action::Publish,
        Some(soon()),
        Some(bobs.revision_id),
    )
    .await
    .expect("set")
    .expect("a schedule");
    assert_eq!(set.base_revision, Some(bobs.revision_id));
}

/// D12: the history walk trusted application clocks: a revision by someone else written by an
/// instance whose clock lags sorted below the schedule's base and was published.
#[corlith_db::test]
async fn d12_a_skewed_clock_cannot_slip_a_revision_past_a_schedule(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let alice = editor(ctx, "alice").await;
    let bob = editor(ctx, "bob").await;
    let item = story(ctx, &alice, false, json!({})).await;
    let set = schedule::set(
        ctx,
        &alice,
        &Actor::principal(&alice),
        &name("content"),
        item.id,
        Action::Publish,
        Some(soon()),
        Some(item.revision_id),
    )
    .await
    .expect("set")
    .expect("a schedule");
    let bobs = set_published(ctx, &bob, item.id, false).await;
    // Bob's instance's clock was ten seconds behind.
    ctx.db
        .execute(
            &Query::update()
                .table("entity_revisions")
                .value(
                    "created_at",
                    Timestamp::saturating(item.updated_at - chrono::TimeDelta::seconds(10)),
                )
                .and_where(Expr::col("id").eq(bobs.revision_id))
                .to_owned(),
        )
        .await
        .expect("skewed");
    make_due(ctx).await;
    schedule::run_due(ctx).await.expect("ran");
    assert!(
        !ctx.entities.get_raw(item.id).await.expect("item").status,
        "D12: someone else's revision was published past the schedule's base"
    );
    assert_eq!(state_of(ctx, set.id).await, "skipped");

    // The scheduler's own later saves are still theirs to publish.
    let own = story(ctx, &alice, false, json!({})).await;
    let set = schedule::set(
        ctx,
        &alice,
        &Actor::principal(&alice),
        &name("content"),
        own.id,
        Action::Publish,
        Some(soon()),
        Some(own.revision_id),
    )
    .await
    .expect("set")
    .expect("a schedule");
    in_a_request_for_tests(&alice, set_published(ctx, &alice, own.id, false)).await;
    make_due(ctx).await;
    schedule::run_due(ctx).await.expect("ran");
    assert!(ctx.entities.get_raw(own.id).await.expect("item").status);
    assert_eq!(state_of(ctx, set.id).await, "done");
}

/// D13: an unpublish schedule whose run unpublished and then lost its claim before `finish`
/// was taken over after a manual republish, and unpublished again.
#[corlith_db::test]
async fn d13_a_taken_over_unpublish_does_not_undo_a_manual_republish(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let alice = editor(ctx, "alice").await;
    let admin = administrator(ctx, "root").await;
    let item = story(ctx, &alice, true, json!({})).await;
    let set = schedule::set(
        ctx,
        &alice,
        &Actor::principal(&alice),
        &name("content"),
        item.id,
        Action::Unpublish,
        Some(soon()),
        Some(item.revision_id),
    )
    .await
    .expect("set")
    .expect("a schedule");
    make_due(ctx).await;
    schedule::run_due(ctx).await.expect("ran");
    assert!(!ctx.entities.get_raw(item.id).await.expect("item").status);
    // As if that run had died before recording `done`.
    ctx.db
        .execute(
            &Query::update()
                .table(SCHEDULES)
                .value("state", "running")
                .value(
                    "claimed_until",
                    Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::minutes(1)),
                )
                .and_where(Expr::col("id").eq(set.id))
                .to_owned(),
        )
        .await
        .expect("crashed");
    set_published(ctx, &admin, item.id, true).await;
    schedule::run_due(ctx).await.expect("ran");
    assert!(
        ctx.entities.get_raw(item.id).await.expect("item").status,
        "D13: a taken-over unpublish undid a manual republish"
    );
    assert_eq!(state_of(ctx, set.id).await, "skipped");
}

// -- D14 ------------------------------------------------------------------------------------

/// D14: a revert rewrote a field the reverting principal sees but is not offered by the entry
/// form (the form and the API both refuse that write).
#[corlith_db::test]
async fn d14_a_revert_keeps_the_fields_the_form_does_not_offer(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    ctx.hooks.register(
        "entity.content.story.prepare_form",
        "seo",
        0,
        handler_fn(|payload: Value| async move {
            if payload["principal_class"] == json!("administrator") {
                return Ok(json!({}));
            }
            let kept: Vec<Value> = payload["components"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|component| component["key"] != "field:seo")
                .collect();
            Ok(json!({ "components": kept }))
        }),
    );
    let admin = administrator(ctx, "root").await;
    let ed = editor(ctx, "eddie").await;
    let first = ctx
        .entity_access
        .create(
            &admin,
            name("content"),
            name("story"),
            edit("v1", true, json!({ "seo": "one" })),
        )
        .await
        .expect("v1");
    ctx.entity_access
        .update(
            &admin,
            first.id,
            first.revision_id,
            edit("v2", true, json!({ "seo": "two" })),
        )
        .await
        .expect("v2");
    let reverted = ctx
        .entity_access
        .revert(&ed, first.id, first.revision_id)
        .await
        .expect("reverted");
    assert_eq!(reverted.title, "v1");
    assert_eq!(
        ctx.entities.get_raw(first.id).await.expect("stored").fields["seo"],
        json!("two"),
        "D14: a revert rewrote a field the form does not offer the reverter"
    );
}

// -- D19 ------------------------------------------------------------------------------------

/// D19: removing a language by configuration import left its translate grants in place, so
/// adding the language again silently restored its former translators.
#[corlith_db::test]
async fn d19_removing_a_language_by_import_retires_its_translate_grants(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    translator(ctx, "tom").await;
    let dir = tempfile::tempdir().expect("dir");
    corlith_kernel::config_transfer::export_to_dir(ctx, &Actor::testing_operator(), dir.path())
        .await
        .expect("exported");
    let mut without_french = languages();
    without_french
        .languages
        .retain(|language| language.code != "fr");
    std::fs::write(
        dir.path()
            .join(format!("{}.yml", language::SETTINGS_DOCUMENT)),
        serde_yaml_ng::to_string(&without_french).expect("yaml"),
    )
    .expect("written");
    // The export holds the role's grant too; the import must still retire it.
    governance::import_config(
        ctx,
        &Actor::testing_operator(),
        corlith_kernel::config_transfer::Documents::from_dir(dir.path()).expect("documents"),
        false,
    )
    .await
    .expect("imported");
    let held = ctx
        .roles
        .permissions_of("translator_fr")
        .await
        .expect("role");
    assert!(
        !held
            .iter()
            .any(|permission| permission == "language.fr.translate"),
        "D19: a removed language's translate grant survived the import"
    );
}

// -- D21 ------------------------------------------------------------------------------------

/// D21: the language a translation was made from was never checked (it went into a 12
/// character column after the translation had been written).
#[corlith_db::test]
async fn d21_a_translations_source_must_be_one_of_the_items_languages(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    let ed = editor(ctx, "eddie").await;
    let x = story(ctx, &ed, true, json!({})).await;
    let long = "x".repeat(40);
    for source in [long.as_str(), "de"] {
        let added = translation::add(
            ctx,
            &ed,
            x.id,
            "fr",
            Some(source),
            edit("FR", true, json!({})),
        )
        .await;
        assert!(refused_on(&added, "source"), "D21: {source}: {added:?}");
    }
    assert!(
        translation::translation_in(ctx, &x, "fr")
            .await
            .expect("read")
            .is_none(),
        "D21: a refused translation was written"
    );
    translation::add(
        ctx,
        &ed,
        x.id,
        "de",
        Some("en"),
        edit("DE", true, json!({})),
    )
    .await
    .expect("from the original's language");
    translation::add(
        ctx,
        &ed,
        x.id,
        "fr",
        Some("de"),
        edit("FR", true, json!({})),
    )
    .await
    .expect("from an existing translation");
}
