//! Exploit tests for the fourteenth security review, kernel side, on every backend. Each test
//! failed against the code the review read and passes with its fix.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use corlith_auth::{NewRole, NewUser, Principal, User};
use corlith_core::{Identifier, Settings, handler_fn};
use corlith_db::Db;
use corlith_entity::{Entity, FieldDefinition, Subtype};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::language::translation;
use corlith_kernel::language::{self, Direction, Language, LanguageSettings};
use corlith_kernel::media::{MEDIA_UPLOAD, NewUpload};
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use corlith_media::{FileRecord, Visibility};
use serde_json::{Map, Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";
const CLIENT: IpAddr = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 14));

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
    settings.api.enabled = true;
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

/// English (the site language) and French.
async fn configure(ctx: &AppContext) {
    let mut settings = LanguageSettings::default();
    settings.languages.push(language_of("fr", "Français"));
    language::save_settings(ctx, &Actor::testing_operator(), settings)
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

/// `story`: per-language `summary` and `poster`; shared `audience`.
async fn stories(ctx: &AppContext) -> Subtype {
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("story"), "Story")
                .with_field(
                    FieldDefinition::new(name("summary"), "Summary", name("text"))
                        .per_language(true),
                )
                .with_field(
                    FieldDefinition::new(name("poster"), "Poster", name("image"))
                        .per_language(true),
                )
                .with_field(FieldDefinition::new(
                    name("audience"),
                    "Audience",
                    name("text"),
                )),
        )
        .await
        .expect("subtype")
}

/// Edits any story, sees everything, uploads.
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
            ],
        )
        .await;
    }
    principal(ctx, Some(&user(ctx, username, &["editor"]).await)).await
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

async fn upload(ctx: &AppContext, who: &Principal, visibility: Visibility) -> FileRecord {
    ctx.media
        .upload(
            ctx,
            who,
            &Actor::principal(who),
            Some(CLIENT),
            NewUpload {
                filename: "poster.png".to_owned(),
                declared_type: None,
                visibility,
            },
            png().as_slice(),
        )
        .await
        .expect("uploaded")
}

async fn api_get(app: &App, path: &str) -> TestResponse {
    let request = Request::builder()
        .method(Method::GET)
        .uri(path)
        .body(Body::empty())
        .expect("request");
    TestClient::new(app.router())
        .send_without_xsrf(request)
        .await
}

/// A field access module: hides `summary` and `poster` on items whose shared `audience` is
/// `"staff"`, and on the item ids in `hidden_ids`. It records every payload it is sent.
fn staff_only(ctx: &AppContext, hidden_ids: Arc<Mutex<Vec<Uuid>>>, seen: Arc<Mutex<Vec<Value>>>) {
    ctx.hooks.register(
        "entity.content.story.view_fields",
        "staff_only",
        0,
        handler_fn(move |payload: Value| {
            let (hidden_ids, seen) = (Arc::clone(&hidden_ids), Arc::clone(&seen));
            async move {
                seen.lock().expect("lock").push(payload.clone());
                let entity = &payload["entity"];
                let staff = entity["fields"]["audience"] == json!("staff");
                let listed = entity["id"]
                    .as_str()
                    .and_then(|id| Uuid::parse_str(id).ok())
                    .is_some_and(|id| hidden_ids.lock().expect("lock").contains(&id));
                Ok(if staff || listed {
                    json!({ "hidden": ["summary", "poster"] })
                } else {
                    json!({})
                })
            }
        }),
    );
}

// -- E1 -------------------------------------------------------------------------------------

/// E1: field access (and `load` hooks) decided a translation's per-language fields on the
/// translation row alone, which has its own id and none of the shared values a module keys
/// on: a field hidden on the original showed on its translations — on pages, through the API
/// and through file serving.
#[corlith_db::test]
async fn e1_field_access_on_the_original_hides_per_language_fields_of_its_translations(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    let subtype = stories(ctx).await;
    let ed = editor(ctx, "eddie").await;
    let anon = principal(ctx, None).await;
    let hidden_ids = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::new(Mutex::new(Vec::new()));
    staff_only(ctx, Arc::clone(&hidden_ids), Arc::clone(&seen));
    let loads: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    {
        let loads = Arc::clone(&loads);
        ctx.hooks.register(
            "entity.content.story.load",
            "observer",
            0,
            handler_fn(move |payload: Value| {
                let loads = Arc::clone(&loads);
                async move {
                    loads.lock().expect("lock").push(payload.clone());
                    Ok(payload)
                }
            }),
        );
    }

    let file = upload(ctx, &ed, Visibility::Private).await;
    let x = ctx
        .entity_access
        .create(
            &ed,
            name("content"),
            name("story"),
            edit(
                "Staff",
                true,
                json!({ "audience": "staff", "summary": "EN" }),
            ),
        )
        .await
        .expect("story");
    let fr = translation::add(
        ctx,
        &ed,
        x.id,
        "fr",
        None,
        edit(
            "Personnel",
            true,
            json!({ "summary": "SECRET-FR", "poster": { "file_id": file.id, "alt": "Poster" } }),
        ),
    )
    .await
    .expect("translated");
    let fr: Entity = ctx.entities.get_raw(fr.id).await.expect("stored");

    let shown = translation::shown(ctx, &anon, &x, Some("fr"))
        .await
        .expect("shown")
        .expect("a version");
    assert_eq!(shown.language, "fr", "the French version is public");
    assert!(
        !shown.fields.contains_key("summary"),
        "E1: a per-language field hidden on the original shows on its translation"
    );
    let visible = ctx
        .display
        .visible_fields(&anon, &fr, &subtype)
        .await
        .expect("decided");
    assert!(
        !visible.contains("summary") && !visible.contains("poster"),
        "E1: field access on a translation ignores its original: {visible:?}"
    );
    // The item in French, and the translation as its item's sub-resource (a translation's own
    // id is no item of the API since the language work).
    for path in [
        format!("/api/v1/types/story/items/{}?language=fr", x.id),
        format!("/api/v1/types/story/items/{}/translations/fr", x.id),
    ] {
        let api = api_get(&app, &path).await;
        assert_eq!(api.status, StatusCode::OK, "{}", api.text());
        assert!(api.text().contains("Personnel"), "{}", api.text());
        assert!(
            !api.text().contains("SECRET-FR"),
            "E1: the API shows a translation's field hidden on its original: {}",
            api.text()
        );
    }
    assert_eq!(
        api_get(&app, &format!("/api/v1/types/story/items/{}", fr.id))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert!(
        !ctx.media
            .may_view(ctx, &anon, &file)
            .await
            .expect("decided"),
        "E1: a private file in a per-language field hidden on the original is served"
    );

    // Field access hooks and `load` hooks of a translation are told its original.
    assert!(
        seen.lock().expect("lock").iter().any(|payload| {
            payload["entity"]["id"] == json!(fr.id) && payload["original"]["id"] == json!(x.id)
        }),
        "E1: a field access hook on a translation is not told its original"
    );
    ctx.entities.get(fr.id).await.expect("loaded");
    assert!(
        loads
            .lock()
            .expect("lock")
            .iter()
            .any(|payload| { payload["originals"][fr.id.to_string()]["id"] == json!(x.id) }),
        "E1: a load hook on a translation is not told its original"
    );

    // The same by item id, with no shared value to key on: hiding on the original hides on
    // every translation.
    let y = ctx
        .entity_access
        .create(
            &ed,
            name("content"),
            name("story"),
            edit("Listed", true, json!({ "audience": "public" })),
        )
        .await
        .expect("story");
    let y_fr = translation::add(
        ctx,
        &ed,
        y.id,
        "fr",
        None,
        edit("Liste", true, json!({ "summary": "ALSO-SECRET" })),
    )
    .await
    .expect("translated");
    hidden_ids.lock().expect("lock").push(y.id);
    let shown = translation::shown(ctx, &anon, &y, Some("fr"))
        .await
        .expect("shown")
        .expect("a version");
    assert!(!shown.fields.contains_key("summary"));
    let api = api_get(&app, &format!("/api/v1/types/story/items/{}", y_fr.id)).await;
    assert!(!api.text().contains("ALSO-SECRET"), "{}", api.text());
    // Nothing else is hidden: a public item's translation shows its fields.
    hidden_ids.lock().expect("lock").clear();
    let shown = translation::shown(ctx, &anon, &y, Some("fr"))
        .await
        .expect("shown")
        .expect("a version");
    assert_eq!(shown.fields.get("summary"), Some(&json!("ALSO-SECRET")));
}

/// E1: a translator may not write a per-language field that is hidden on the original (field
/// access keeps a hidden field at its stored value on every save).
#[corlith_db::test]
async fn e1_a_field_hidden_on_the_original_is_not_written_through_its_translation(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    let ed = editor(ctx, "eddie").await;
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
    let tom = principal(ctx, Some(&user(ctx, "tom", &["translator_fr"]).await)).await;
    let hidden_ids = Arc::new(Mutex::new(Vec::new()));
    staff_only(ctx, hidden_ids, Arc::new(Mutex::new(Vec::new())));
    let x = ctx
        .entity_access
        .create(
            &ed,
            name("content"),
            name("story"),
            edit("Staff", true, json!({ "audience": "staff" })),
        )
        .await
        .expect("story");
    let fr = translation::add(
        ctx,
        &tom,
        x.id,
        "fr",
        None,
        edit("Personnel", false, json!({ "summary": "WRITTEN" })),
    )
    .await
    .expect("translated");
    assert_eq!(
        fr.fields.get("summary"),
        None,
        "E1: a translator wrote a field hidden on the original"
    );
}

// -- E6 -------------------------------------------------------------------------------------

/// E6: a configuration import by an account that does not administer languages computed the
/// language settings after the import from the archive alone: a menus-only archive counted
/// every language as removed, so it revoked every translator's grants — or, with content in
/// those languages, refused the whole import.
#[corlith_db::test]
async fn e6_a_partial_import_neither_revokes_translate_grants_nor_is_refused(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    let ed = editor(ctx, "eddie").await;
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
    role(
        ctx,
        "menu_keeper",
        &[corlith_kernel::paths::MENUS_ADMINISTER],
    )
    .await;
    let keeper = principal(ctx, Some(&user(ctx, "mona", &["menu_keeper"]).await)).await;
    let x = ctx
        .entity_access
        .create(
            &ed,
            name("content"),
            name("story"),
            edit("Original", true, json!({})),
        )
        .await
        .expect("story");
    translation::add(ctx, &ed, x.id, "fr", None, edit("FR", true, json!({})))
        .await
        .expect("content in French");

    // A menus-only archive, imported from the admin's import page (a session, whose password
    // the page took and shows the gate the proof of: an actor with no stated origin is refused
    // the import, thirty-seventh review AD2, and a session without the proof too, thirty-eighth
    // review AE5).
    let dir = tempfile::tempdir().expect("dir");
    let corlith_kernel::step_up::StepUp::Confirmed(proof) =
        corlith_kernel::step_up::confirm_password(
            ctx,
            keeper.user_id().expect("an account"),
            PASSWORD,
        )
        .await
        .expect("checked")
    else {
        panic!("the password is right");
    };
    let imported = governance::import_config(
        ctx,
        &Actor::principal(&keeper)
            .from_origin(
                governance::Origin::testing(governance::Bearer::Session, false)
                    .with_session("0123456789abcdef".to_owned()),
            )
            .with_password(proof)
            .expect("its own account's proof"),
        corlith_kernel::config_transfer::Documents::from_dir(dir.path()).expect("documents"),
        false,
    )
    .await;
    assert!(
        imported.is_ok(),
        "E6: an import that does not touch the languages was refused: {imported:?}"
    );
    assert!(
        ctx.languages
            .settings()
            .await
            .expect("settings")
            .language("fr")
            .is_some()
    );
    let held = ctx
        .roles
        .permissions_of("translator_fr")
        .await
        .expect("role");
    assert!(
        held.iter()
            .any(|permission| permission == "language.fr.translate"),
        "E6: an import that kept French revoked its translators' grants"
    );
}

// -- D23 residual ---------------------------------------------------------------------------

/// D23 (fourteenth review E12): the list form of `edit_own`/`delete_own` matched a
/// translation's stored owner — the original's owner when it was added — so after the item
/// changed hands its new owner could not see its unpublished translations.
#[corlith_db::test]
async fn d23_listing_own_translations_follows_the_originals_current_owner(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    let ed = editor(ctx, "eddie").await;
    role(
        ctx,
        "own",
        &[
            "content.story.create",
            "content.story.edit_own",
            "content.view_published",
        ],
    )
    .await;
    let alice = principal(ctx, Some(&user(ctx, "alice", &["own"]).await)).await;
    let bob_user = user(ctx, "bob", &["own"]).await;
    let x = ctx
        .entity_access
        .create(
            &alice,
            name("content"),
            name("story"),
            edit("Draft", false, json!({})),
        )
        .await
        .expect("story");
    let fr = translation::add(ctx, &ed, x.id, "fr", None, edit("FR", false, json!({})))
        .await
        .expect("translated");
    ctx.entities
        .edit(
            x.id,
            x.revision_id,
            corlith_entity::RevisionMeta::new(None, "handed over"),
            move |data| {
                data.owner_id = Some(bob_user.id);
                Ok(())
            },
        )
        .await
        .expect("owner changed");
    let bob = principal(ctx, Some(&user_named(ctx, "bob").await)).await;
    let decided = |who: Principal, entity: Entity| async move {
        ctx.entity_access
            .allows(
                &who,
                corlith_kernel::Operation::View,
                &corlith_kernel::Target::entity(&entity),
            )
            .await
            .expect("decided")
    };
    let fr = ctx.entities.get_raw(fr.id).await.expect("stored");
    assert!(
        decided(bob.clone(), fr.clone()).await,
        "D23: the original's new owner does not see its unpublished translation"
    );
    assert!(!decided(alice, fr).await, "the former owner sees nothing");
}

async fn user_named(ctx: &AppContext, username: &str) -> User {
    ctx.users
        .find_by_username(username)
        .await
        .expect("read")
        .expect("exists")
}

// -- D5 residual ----------------------------------------------------------------------------

/// D5 (fourteenth review E12): deleting a version of an item is a change of the item, but the
/// cascade that deletes an original's translations did not ask the original's `update` hooks.
#[corlith_db::test]
async fn d5_the_cascade_over_translations_asks_the_originals_update_hooks(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    let ed = editor(ctx, "eddie").await;
    let x = ctx
        .entity_access
        .create(
            &ed,
            name("content"),
            name("story"),
            edit("X", true, json!({})),
        )
        .await
        .expect("story");
    let fr = translation::add(ctx, &ed, x.id, "fr", None, edit("FR", true, json!({})))
        .await
        .expect("translated");
    let held = x.id;
    ctx.hooks.register(
        "entity.access",
        "update_lock",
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
    let deleted = ctx.entity_access.delete(&ed, x.id).await;
    assert!(
        deleted.is_err(),
        "D5: the cascade deleted the translations of an item whose changes are refused"
    );
    assert!(ctx.entities.get_raw(fr.id).await.is_ok());
}

// -- E9 -------------------------------------------------------------------------------------

/// E9 (Info): an allow-list restriction is false on a translation row, so it hid every
/// translation (fails closed); the documented form for allowing items in every language works.
#[corlith_db::test]
async fn e9_an_allow_list_restriction_written_for_rows_keeps_translations(db: Db) {
    use corlith_entity::{EntityQuery, Restriction};
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    let ed = editor(ctx, "eddie").await;
    let anon = principal(ctx, None).await;
    let mut french = Vec::new();
    let mut items = Vec::new();
    for title in ["Allowed", "Other"] {
        let item = ctx
            .entity_access
            .create(
                &ed,
                name("content"),
                name("story"),
                edit(title, true, json!({})),
            )
            .await
            .expect("story");
        let fr = translation::add(ctx, &ed, item.id, "fr", None, edit(title, true, json!({})))
            .await
            .expect("translated");
        items.push(item.id);
        french.push(fr.id);
    }
    let allowed = items[0];
    let for_rows = Arc::new(Mutex::new(false));
    {
        let for_rows = Arc::clone(&for_rows);
        ctx.hooks.register(
            "entity.restrict_query",
            "allow_list",
            0,
            handler_fn(move |_payload: Value| {
                let for_rows = *for_rows.lock().expect("lock");
                async move {
                    let ids = Restriction::Ids(vec![allowed]);
                    let restriction = if for_rows {
                        Restriction::AnyOf(vec![Restriction::Translation(true), ids])
                    } else {
                        ids
                    };
                    Ok(json!({ "restrictions": [restriction] }))
                }
            }),
        );
    }
    let listed = || async {
        ctx.entity_access
            .query(
                &anon,
                EntityQuery::new(name("content"))
                    .every_row()
                    .languages(["fr".to_owned()]),
            )
            .await
            .expect("listed")
            .items
            .into_iter()
            .map(|item| item.id)
            .collect::<Vec<Uuid>>()
    };
    assert!(
        listed().await.is_empty(),
        "an allow-list restriction hides every translation (fails closed)"
    );
    *for_rows.lock().expect("lock") = true;
    assert_eq!(listed().await, vec![french[0]]);
}
