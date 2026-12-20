//! Exploit tests for the eleventh security review, kernel side, on every backend.

use std::net::{IpAddr, Ipv4Addr};

use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use corlith_auth::{NewRole, NewUser, Principal, User};
use corlith_core::{Error, HookBus, Identifier, Settings, handler_fn};
use corlith_db::Db;
use corlith_entity::{Entity, FieldDefinition, Subtype};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::governance::api_tokens::{self, NewToken};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::media::{MEDIA_UPLOAD, NewUpload};
use corlith_kernel::terms::{self, PARENT_FIELD, TreeEntry};
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use corlith_media::{FileRecord, Visibility};
use serde_json::{Map, Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";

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

fn site_settings(settings: &mut Settings, renditions: bool) {
    let renditions = if renditions {
        json!([{ "name": "thumb", "operations": [{ "op": "scale", "width": 4 }] }])
    } else {
        json!([])
    };
    settings.media = serde_json::from_value(json!({
        "upload": { "max_bytes": 64 * 1024, "allowed_types": ["image/png", "text/plain"] },
        "renditions": renditions,
    }))
    .expect("media settings");
    settings.api.enabled = true;
}

async fn app(db: Db) -> App {
    AppBuilder::testing(db)
        .settings(|settings| site_settings(settings, true))
        .build()
        .await
        .expect("builds")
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

const CLIENT: IpAddr = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7));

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

async fn create_subtype(ctx: &AppContext, subtype: Subtype) {
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("subtype");
}

/// `album`: an image and a file. `note`: formatted text.
async fn albums_and_notes(ctx: &AppContext) {
    create_subtype(
        ctx,
        Subtype::new(name("content"), name("album"), "Album")
            .with_field(FieldDefinition::new(name("cover"), "Cover", name("image")))
            .with_field(FieldDefinition::new(
                name("attachment"),
                "Attachment",
                name("file"),
            )),
    )
    .await;
    create_subtype(
        ctx,
        Subtype::new(name("content"), name("note"), "Note").with_field(FieldDefinition::new(
            name("body"),
            "Body",
            name("formatted_text"),
        )),
    )
    .await;
}

fn edit(title: &str, fields: Value) -> EntityEdit {
    EntityEdit {
        title: title.to_owned(),
        published: true,
        fields: fields.as_object().cloned().unwrap_or_default(),
    }
}

/// A handler as a plugin's alter is delivered (a provider that is not the kernel's).
fn alter(ctx: &AppContext, hook: &str, change: impl Fn(&mut Value) + Send + Sync + 'static) {
    let change = std::sync::Arc::new(change);
    ctx.hooks.register(
        hook,
        "test_plugin",
        HookBus::DEFAULT_PRIORITY,
        handler_fn(move |mut payload: Value| {
            let change = std::sync::Arc::clone(&change);
            async move {
                change(&mut payload);
                Ok(payload)
            }
        }),
    );
}

fn refused_on(result: &Result<Entity, Error>, field: &str) -> bool {
    matches!(result, Err(Error::Validation(errors)) if !errors.get(field).is_empty())
}

async fn anonymous_fetch(ctx: &AppContext, file: &FileRecord) -> Result<(), Error> {
    let anonymous = principal(ctx, None).await;
    ctx.media
        .serve(
            ctx,
            &anonymous,
            file.id,
            &Method::GET,
            &HeaderMap::new(),
            None,
        )
        .await
        .map(drop)
}

// -- B1 -------------------------------------------------------------------------------------

/// B1: a plugin's `before_save` alter ran at the saving principal's authority: whenever an
/// administrator saved, it could attach anyone's private file (which then became public with
/// the published item). A value a handler introduces is the handler's, and a handler may
/// attach no file.
#[corlith_db::test]
async fn b1_a_before_save_alter_cannot_attach_a_private_file_under_an_admins_save(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    albums_and_notes(ctx).await;
    role(ctx, "author", &[MEDIA_UPLOAD]).await;
    let alice = principal(ctx, Some(&user(ctx, "alice", &["author"]).await)).await;
    let secret = upload(ctx, &alice, Visibility::Private).await;
    let admin = principal(ctx, Some(&user(ctx, "root", &["administrator"]).await)).await;
    let existing = ctx
        .entity_access
        .create(
            &admin,
            name("content"),
            name("album"),
            edit("Kept", json!({})),
        )
        .await
        .expect("an album without the hook");
    let file_id = secret.id;
    alter(ctx, "entity.content.album.before_save", move |payload| {
        if payload["title"] != json!("Dropped") {
            payload["fields"]["attachment"] = json!({ "file_id": file_id });
        }
    });

    let created = ctx
        .entity_access
        .create(
            &admin,
            name("content"),
            name("album"),
            edit("New", json!({})),
        )
        .await;
    assert!(
        refused_on(&created, "fields.attachment"),
        "B1: a before_save alter attached a private file under an admin's save: {created:?}"
    );
    let updated = ctx
        .entity_access
        .update(
            &admin,
            existing.id,
            existing.revision_id,
            edit("Kept", json!({})),
        )
        .await;
    assert!(
        refused_on(&updated, "fields.attachment"),
        "B1: the same on update: {updated:?}"
    );
    assert!(
        matches!(anonymous_fetch(ctx, &secret).await, Err(Error::NotFound(_))),
        "B1: the private file became public"
    );

    // What stays allowed: the admin's own choice passes through the handler unchanged, and a
    // handler may drop a value.
    let own = ctx
        .entity_access
        .create(
            &admin,
            name("content"),
            name("album"),
            edit("Own", json!({ "attachment": { "file_id": secret.id } })),
        )
        .await
        .expect("what the admin submitted is the admin's");
    assert_eq!(own.fields["attachment"]["file_id"], json!(secret.id));
    ctx.hooks.remove_provider("test_plugin");
    alter(ctx, "entity.content.album.before_save", |payload| {
        payload["fields"]
            .as_object_mut()
            .map(|fields| fields.remove("attachment"));
    });
    let dropped = ctx
        .entity_access
        .update(
            &admin,
            own.id,
            own.revision_id,
            edit("Dropped", json!({ "attachment": { "file_id": secret.id } })),
        )
        .await
        .expect("a handler may drop a value");
    assert!(dropped.fields.get("attachment").is_none());
}

/// B1: the same for formatted text: a `before_save` or `normalize_field` alter authored text in
/// a format only the saving administrator may use.
#[corlith_db::test]
async fn b1_a_before_save_or_normalize_alter_cannot_author_formatted_text(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    albums_and_notes(ctx).await;
    let admin = principal(ctx, Some(&user(ctx, "root", &["administrator"]).await)).await;
    let plain = json!({ "body": { "value": "hello", "format": "plain" } });
    let forged =
        json!({ "value": "<img src=x><a href=\"https://evil.example/\">x</a>", "format": "rich" });

    let value = forged.clone();
    alter(ctx, "entity.content.note.before_save", move |payload| {
        payload["fields"]["body"] = value.clone();
    });
    let created = ctx
        .entity_access
        .create(
            &admin,
            name("content"),
            name("note"),
            edit("Note", plain.clone()),
        )
        .await;
    assert!(
        refused_on(&created, "fields.body"),
        "B1: a before_save alter authored rich text under an admin's save: {created:?}"
    );
    ctx.hooks.remove_provider("test_plugin");

    let value = forged.clone();
    alter(
        ctx,
        "entity.content.note.body.normalize_field",
        move |payload| {
            payload["value"] = value.clone();
        },
    );
    let created = ctx
        .entity_access
        .create(
            &admin,
            name("content"),
            name("note"),
            edit("Note", plain.clone()),
        )
        .await;
    assert!(
        refused_on(&created, "fields.body"),
        "B1: a normalize_field alter authored rich text under an admin's save: {created:?}"
    );
    ctx.hooks.remove_provider("test_plugin");

    // The stored value may be kept by a handler on a later save (another field changes).
    let note = ctx
        .entity_access
        .create(
            &admin,
            name("content"),
            name("note"),
            edit("Note", plain.clone()),
        )
        .await
        .expect("no handler");
    let stored = note.fields["body"].clone();
    alter(ctx, "entity.content.note.before_save", move |payload| {
        payload["fields"]["body"] = stored.clone();
    });
    ctx.entity_access
        .update(
            &admin,
            note.id,
            note.revision_id,
            edit(
                "Renamed",
                json!({ "body": { "value": "changed", "format": "plain" } }),
            ),
        )
        .await
        .expect("a handler may put back the stored value");
}

// -- the web API ----------------------------------------------------------------------------

/// A token for `owner` (made by the command line).
async fn token(ctx: &AppContext, owner: Uuid, scopes: Option<&[&str]>) -> String {
    api_tokens::create(
        ctx,
        &Actor::testing_operator(),
        NewToken {
            owner,
            name: "test".to_owned(),
            scopes: scopes.map(|s| s.iter().map(|p| (*p).to_owned()).collect()),
            expires_in_days: None,
        },
    )
    .await
    .expect("token")
    .token
    .expose()
    .to_owned()
}

async fn call(
    app: &App,
    method: Method,
    path: &str,
    token: &str,
    body: Option<&Value>,
    headers: &[(&str, &str)],
) -> TestResponse {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {token}"));
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    for (key, value) in headers {
        builder = builder.header(*key, *value);
    }
    let request = builder
        .body(match body {
            Some(body) => Body::from(body.to_string()),
            None => Body::empty(),
        })
        .expect("request");
    TestClient::new(app.router())
        .send_without_xsrf(request)
        .await
}

async fn get(app: &App, path: &str, token: &str) -> TestResponse {
    call(app, Method::GET, path, token, None, &[]).await
}

/// `story`: a number and a reference.
async fn stories(ctx: &AppContext) {
    create_subtype(
        ctx,
        Subtype::new(name("content"), name("story"), "Story")
            .with_field(FieldDefinition::new(
                name("rating"),
                "Rating",
                name("integer"),
            ))
            .with_field(
                FieldDefinition::new(name("related"), "Related", name("entity_reference"))
                    .settings(json!({ "target_type": "content", "on_delete": "set_null" })),
            ),
    )
    .await;
}

async fn story(ctx: &AppContext, owner: Option<Uuid>, title: &str, fields: Value) -> Uuid {
    let data = corlith_entity::EntityData {
        title: title.to_owned(),
        status: true,
        owner_id: owner,
        fields: fields.as_object().cloned().unwrap_or_default(),
        ..corlith_entity::EntityData::default()
    };
    ctx.entities
        .create(
            corlith_entity::NewEntity::new(name("content"), name("story"), data),
            corlith_entity::RevisionMeta::new(owner, "Created"),
        )
        .await
        .expect("story")
        .id
}

/// Field access: `fields` are hidden from everyone without `content.view_unpublished`.
fn hide_from_readers(ctx: &AppContext, fields: &'static [&'static str]) {
    ctx.hooks.register(
        "entity.content.story.view_fields",
        "test",
        HookBus::DEFAULT_PRIORITY,
        handler_fn(move |payload: Value| async move {
            let privileged = payload["context"]["permissions"]
                .as_array()
                .is_some_and(|list| list.iter().any(|p| p == "content.view_unpublished"));
            Ok(if privileged {
                json!({})
            } else {
                json!({ "hidden": fields })
            })
        }),
    );
}

/// B2: `expand` read the reference from the item *before* field access, so a reader got
/// the hidden reference's target in `expanded`.
#[corlith_db::test]
async fn b2_expand_does_not_reveal_a_hidden_reference(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    role(ctx, "reader", &["content.view_published", "api.tokens.own"]).await;
    hide_from_readers(ctx, &["related"]);
    let reader = token(ctx, user(ctx, "reader1", &["reader"]).await.id, None).await;
    let b = story(ctx, None, "Target", json!({})).await;
    let a = story(ctx, None, "Source", json!({ "related": b.to_string() })).await;

    let one = get(
        &app,
        &format!("/api/v1/types/story/items/{a}?expand=related"),
        &reader,
    )
    .await;
    assert_eq!(one.status, StatusCode::OK, "{}", one.text());
    let body = one.json();
    assert!(body["item"]["fields"].get("related").is_none(), "{body}");
    assert_eq!(
        body["expanded"],
        json!({}),
        "B2: expand revealed a hidden reference: {body}"
    );
    let list = get(&app, "/api/v1/types/story/items?expand=related", &reader).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.text());
    assert_eq!(
        list.json()["expanded"],
        json!({}),
        "B2: the list's expand revealed a hidden reference: {}",
        list.text()
    );
}

/// B4: `/api/v1/users` needed only `user.view`, which a site may grant to every signed-in
/// account: any account could list every e-mail address and search by them. Content writes
/// skipped the admin's `admin.access` too.
#[corlith_db::test]
async fn b4_the_account_directory_and_content_writes_need_what_the_admin_needs(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    role(ctx, "member", &["user.view", "api.tokens.own"]).await;
    role(
        ctx,
        "staff",
        &["admin.access", "user.view", "api.tokens.own"],
    )
    .await;
    role(
        ctx,
        "people",
        &[
            "admin.access",
            "user.view",
            "user.administer",
            "api.tokens.own",
        ],
    )
    .await;
    role(
        ctx,
        "contributor",
        &[
            "content.view_published",
            "content.story.create",
            "content.story.edit_own",
            "api.tokens.own",
        ],
    )
    .await;
    let member = user(ctx, "member1", &["member"]).await;
    let staff = user(ctx, "staff1", &["staff"]).await;
    let people = user(ctx, "people1", &["people"]).await;
    let member_token = token(ctx, member.id, None).await;
    let staff_token = token(ctx, staff.id, None).await;
    let people_token = token(ctx, people.id, None).await;

    let listed = get(&app, "/api/v1/users", &member_token).await;
    assert_eq!(
        listed.status,
        StatusCode::FORBIDDEN,
        "B4: `user.view` alone listed every account: {}",
        listed.text()
    );
    let other = get(&app, &format!("/api/v1/users/{}", staff.id), &member_token).await;
    assert_eq!(other.status, StatusCode::NOT_FOUND, "{}", other.text());
    let own = get(&app, &format!("/api/v1/users/{}", member.id), &member_token).await;
    assert_eq!(own.json()["email"], json!("member1@example.com"));

    // Staff list accounts, but see no one's address but their own, and cannot search.
    let listed = get(&app, "/api/v1/users", &staff_token).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text());
    for account in listed.json()["items"].as_array().expect("items") {
        let own = account["id"] == json!(staff.id);
        assert_eq!(
            account["email"].is_null(),
            !own,
            "B4: an address shown to staff: {account}"
        );
    }
    let searched = get(&app, "/api/v1/users?q=member1%40example.com", &staff_token).await;
    assert_eq!(
        searched.status,
        StatusCode::FORBIDDEN,
        "{}",
        searched.text()
    );
    // Those who administer accounts see and search addresses.
    let searched = get(&app, "/api/v1/users?q=member1%40example.com", &people_token).await;
    assert_eq!(searched.status, StatusCode::OK, "{}", searched.text());
    assert_eq!(
        searched.json()["items"][0]["email"],
        json!("member1@example.com")
    );

    // Content writes: not without `admin.access`.
    let contributor = user(ctx, "contrib", &["contributor"]).await;
    let contributor_token = token(ctx, contributor.id, None).await;
    let created = call(
        &app,
        Method::POST,
        "/api/v1/types/story/items",
        &contributor_token,
        Some(&json!({ "title": "Through the side door" })),
        &[],
    )
    .await;
    assert_eq!(
        created.status,
        StatusCode::FORBIDDEN,
        "B4: a role without admin.access wrote through the API: {}",
        created.text()
    );
}

/// B5: field access hid `rating` from a writer's reads, but the entry form still offered it:
/// the writer could overwrite it blind (and the edit form showed it).
#[corlith_db::test]
async fn b5_a_hidden_field_can_be_neither_written_nor_read_back(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    role(
        ctx,
        "writer",
        &[
            "admin.access",
            "content.view_published",
            "content.story.create",
            "content.story.edit_own",
            "api.tokens.own",
        ],
    )
    .await;
    hide_from_readers(ctx, &["rating"]);
    let writer = user(ctx, "writer1", &["writer"]).await;
    let text = token(ctx, writer.id, None).await;
    let id = story(ctx, Some(writer.id), "Rated", json!({ "rating": 42 })).await;
    let path = format!("/api/v1/types/story/items/{id}");
    let read = get(&app, &path, &text).await;
    assert!(read.json()["item"]["fields"].get("rating").is_none());
    let etag = read.header("etag").expect("etag").to_owned();
    let patched = call(
        &app,
        Method::PATCH,
        &path,
        &text,
        Some(&json!({ "fields": { "rating": 1 } })),
        &[("if-match", &etag)],
    )
    .await;
    assert_eq!(
        patched.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "B5: a hidden field was writable: {}",
        patched.text()
    );
    let created = call(
        &app,
        Method::POST,
        "/api/v1/types/story/items",
        &text,
        Some(&json!({ "title": "New", "fields": { "rating": 7 } })),
        &[],
    )
    .await;
    assert_eq!(
        created.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "B5: a hidden field was settable: {}",
        created.text()
    );
    // Every other path to the save keeps the stored value of a field the writer cannot see.
    let principal = principal(ctx, Some(&writer)).await;
    let stored = ctx.entities.get_raw(id).await.expect("stored");
    ctx.entity_access
        .update(
            &principal,
            id,
            stored.revision_id,
            edit("Renamed", json!({ "rating": 1 })),
        )
        .await
        .expect("saved");
    assert_eq!(
        ctx.entities.get_raw(id).await.expect("stored").fields["rating"],
        json!(42),
        "B5: a hidden field was overwritten"
    );
    // And a form offers it to no one who cannot see it.
    let subtype = ctx
        .subtypes
        .get(&name("content"), &name("story"))
        .await
        .expect("subtype");
    let offer = ctx
        .display
        .offer(&principal, &subtype, Some(&stored), "default")
        .await
        .expect("offer");
    assert!(!offer.fields().contains("rating"));
}

/// B11: a replay answered the stored response of whichever credential first used the key:
/// a narrower token of the same account got fields only the broader one may see.
#[corlith_db::test]
async fn b11_an_idempotent_replay_discloses_nothing_a_fresh_read_would_not(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    role(
        ctx,
        "editor",
        &[
            "admin.access",
            "content.view_published",
            "content.view_unpublished",
            "content.story.create",
            "content.story.edit_own",
            "api.tokens.own",
        ],
    )
    .await;
    hide_from_readers(ctx, &["rating"]);
    // A handler fills in `rating` (an integer may be set by a handler).
    alter(ctx, "entity.content.story.before_save", |payload| {
        if payload["fields"]["rating"].is_null() {
            payload["fields"]["rating"] = json!(42);
        }
    });
    let editor = user(ctx, "editor1", &["editor"]).await;
    let broad = token(ctx, editor.id, None).await;
    let narrow = token(
        ctx,
        editor.id,
        Some(&[
            "admin.access",
            "content.view_published",
            "content.story.create",
        ]),
    )
    .await;
    let body = json!({ "title": "Once" });
    let first = call(
        &app,
        Method::POST,
        "/api/v1/types/story/items",
        &broad,
        Some(&body),
        &[("idempotency-key", "k1")],
    )
    .await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.text());
    assert_eq!(first.json()["item"]["fields"]["rating"], json!(42));
    let again = call(
        &app,
        Method::POST,
        "/api/v1/types/story/items",
        &narrow,
        Some(&body),
        &[("idempotency-key", "k1")],
    )
    .await;
    assert!(
        again.json()["item"]["fields"].get("rating").is_none(),
        "B11: a replay showed another credential's view: {}",
        again.text()
    );
    // The same credential gets its create back, read afresh.
    let replayed = call(
        &app,
        Method::POST,
        "/api/v1/types/story/items",
        &broad,
        Some(&body),
        &[("idempotency-key", "k1")],
    )
    .await;
    assert_eq!(replayed.status, StatusCode::CREATED, "{}", replayed.text());
    assert_eq!(replayed.header("idempotent-replayed"), Some("true"));
    assert_eq!(replayed.json()["item"]["id"], first.json()["item"]["id"]);
}

/// B14: owning a private file let any token of the owner read it, whatever its scope.
#[corlith_db::test]
async fn b14_a_token_scoped_without_media_does_not_see_its_owners_private_files(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "uploader", &[MEDIA_UPLOAD, "api.tokens.own"]).await;
    let owner = user(ctx, "uploader1", &["uploader"]).await;
    let file = upload(
        ctx,
        &principal(ctx, Some(&owner)).await,
        Visibility::Private,
    )
    .await;
    let path = format!("/api/v1/files/{}", file.id);
    let full = token(ctx, owner.id, None).await;
    assert_eq!(get(&app, &path, &full).await.status, StatusCode::OK);
    let narrow = token(ctx, owner.id, Some(&["api.tokens.own"])).await;
    let response = get(&app, &path, &narrow).await;
    assert_eq!(
        response.status,
        StatusCode::NOT_FOUND,
        "B14: a token without media access read its owner's private file: {}",
        response.text()
    );
}

// -- B7, B8: tree saves ---------------------------------------------------------------------

async fn topics(ctx: &AppContext) {
    terms::create_set(
        ctx,
        &Actor::testing_operator(),
        name("topics"),
        "Topics",
        "",
    )
    .await
    .expect("term set");
}

async fn term_as(
    ctx: &AppContext,
    who: &Principal,
    title: &str,
    published: bool,
    parent: Option<Uuid>,
) -> Entity {
    let mut fields = Map::new();
    if let Some(parent) = parent {
        fields.insert(PARENT_FIELD.to_owned(), json!(parent.to_string()));
    }
    ctx.entity_access
        .create(
            who,
            name("term"),
            name("topics"),
            EntityEdit {
                title: title.to_owned(),
                published,
                fields,
            },
        )
        .await
        .expect("term")
}

async fn parent_of(ctx: &AppContext, id: Uuid) -> Option<String> {
    ctx.entities
        .get_raw(id)
        .await
        .expect("stored")
        .fields
        .get(PARENT_FIELD)
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn entry(id: Uuid, parent: Option<Uuid>) -> TreeEntry {
    TreeEntry {
        id,
        parent,
        position: 0,
    }
}

/// B7: a tree save checked only the plan, then saved term by term: an editor moved their
/// own term under someone else's, the next step was refused, and the first stayed saved —
/// a stored cycle.
#[corlith_db::test]
async fn b7_a_tree_save_is_authorised_up_front_and_all_or_nothing(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    let termer = [
        "term.view_published",
        "term.topics.create",
        "term.topics.edit_own",
    ];
    role(ctx, "termer", &termer).await;
    let editor = principal(ctx, Some(&user(ctx, "eddie", &["termer"]).await)).await;
    let bob = principal(ctx, Some(&user(ctx, "bob", &["termer"]).await)).await;
    let a = term_as(ctx, &editor, "A", true, None).await;
    let b = term_as(ctx, &bob, "B", true, Some(a.id)).await;

    let saved = terms::save_tree(
        ctx,
        &editor,
        &name("topics"),
        &[entry(a.id, Some(b.id)), entry(b.id, None)],
    )
    .await;
    assert!(saved.is_err(), "B7: a move of Bob's term was accepted");
    assert_eq!(
        parent_of(ctx, a.id).await,
        None,
        "B7: the editor's half of the save stayed: a stored cycle"
    );
    assert_eq!(parent_of(ctx, b.id).await, Some(a.id.to_string()));

    // A step that fails midway (a validation handler refuses it) undoes the steps before.
    let admin = principal(ctx, Some(&user(ctx, "root", &["administrator"]).await)).await;
    let top = term_as(ctx, &admin, "Top", true, None).await;
    let x = term_as(ctx, &admin, "X", true, Some(top.id)).await;
    let refuse = term_as(ctx, &admin, "Refuse", true, None).await;
    ctx.hooks.register(
        "entity.term.validate",
        "test",
        HookBus::DEFAULT_PRIORITY,
        handler_fn(|payload: Value| async move {
            Ok(if payload["title"] == json!("Refuse") {
                json!({ "errors": { "title": ["refused"] } })
            } else {
                json!({ "errors": {} })
            })
        }),
    );
    // X to the top first (shallower), then Refuse under X: refused, so X goes back.
    let saved = terms::save_tree(
        ctx,
        &admin,
        &name("topics"),
        &[entry(x.id, None), entry(refuse.id, Some(x.id))],
    )
    .await;
    assert!(saved.is_err());
    assert_eq!(
        parent_of(ctx, x.id).await,
        Some(top.id.to_string()),
        "B7: a partial tree save stayed"
    );
}

/// B8: the tree save named hidden terms in its errors, and answered differently for terms of
/// the set and other ids.
#[corlith_db::test]
async fn b8_tree_save_errors_name_no_term_the_actor_cannot_see(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    let admin = principal(ctx, Some(&user(ctx, "root", &["administrator"]).await)).await;
    let hidden = term_as(ctx, &admin, "Q3 layoffs", false, None).await;
    role(ctx, "staff", &["admin.access"]).await;
    role(
        ctx,
        "termer",
        &["term.view_published", "term.topics.edit_own"],
    )
    .await;
    let staff = principal(ctx, Some(&user(ctx, "staff1", &["staff"]).await)).await;
    let termer = principal(ctx, Some(&user(ctx, "termer1", &["termer"]).await)).await;
    for who in [&staff, &termer] {
        let about_hidden = terms::save_tree(
            ctx,
            who,
            &name("topics"),
            &[entry(hidden.id, Some(hidden.id))],
        )
        .await
        .expect_err("refused")
        .to_string();
        let about_nothing =
            terms::save_tree(ctx, who, &name("topics"), &[entry(Uuid::now_v7(), None)])
                .await
                .expect_err("refused")
                .to_string();
        assert!(
            !about_hidden.contains("Q3 layoffs"),
            "B8: a hidden title in an error: {about_hidden}"
        );
        assert_eq!(
            about_hidden, about_nothing,
            "B8: a hidden term answered differently from no term"
        );
    }
}

// -- B13 ------------------------------------------------------------------------------------

/// B13: a presentation naming an image rendition that was since removed from `[media] renditions`
/// stopped every start.
#[corlith_db::test]
async fn b13_a_removed_image_rendition_does_not_stop_the_site(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    albums_and_notes(ctx).await;
    ctx.config
        .set(
            "presentation.content.album.full",
            &json!({
                "entity_type": "content", "subtype": "album", "name": "full", "label": "Full",
                "components": [{ "field": "cover", "presenter": "image", "settings": { "rendition": "thumb" } }],
            }),
        )
        .await
        .expect("stored");
    drop(app);
    let started = AppBuilder::testing(db)
        .settings(|settings| site_settings(settings, false))
        .build()
        .await;
    assert!(
        started.is_ok(),
        "B13: the site did not start: {:?}",
        started.err()
    );
}

// -- B17, B20 -------------------------------------------------------------------------------

/// B17: a configuration import stored any number of presentations for one content type (the
/// admin allows `MAX_DOCUMENTS_PER_SUBTYPE`).
#[corlith_db::test]
async fn b17_an_import_holds_the_documents_per_content_type_limit(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    albums_and_notes(ctx).await;
    let exported =
        corlith_kernel::config_transfer::export_documents(ctx, &Actor::testing_operator())
            .await
            .expect("export");
    let import = |cards: usize| {
        let mut all = exported.clone();
        for n in 0..cards {
            let card = format!("card{n}");
            all.insert(
                format!("presentation.content.note.{card}"),
                json!({ "entity_type": "content", "subtype": "note", "name": card, "label": "Card" }),
            );
        }
        let dir = tempfile::tempdir().expect("dir");
        for (document, value) in &all {
            std::fs::write(
                dir.path().join(format!("{document}.yml")),
                serde_yaml_ng::to_string(value).expect("yaml"),
            )
            .expect("written");
        }
        let documents =
            corlith_kernel::config_transfer::Documents::from_dir(dir.path()).expect("documents");
        async move { governance::import_config(ctx, &Actor::testing_operator(), documents, false).await }
    };
    // `full` and `summary` always exist: room for the rest.
    let most = corlith_kernel::display::MAX_DOCUMENTS_PER_SUBTYPE - 2;
    import(most).await.expect("within the limit");
    assert!(
        import(most + 1).await.is_err(),
        "B17: an import stored more presentations than a content type may have"
    );
}

/// B20: a `load` reply could repeat a stored item (`[a, a]` for a stored `[a, b]`).
#[corlith_db::test]
async fn b20_a_load_reply_cannot_repeat_a_stored_item(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    create_subtype(
        ctx,
        Subtype::new(name("content"), name("list"), "List").with_field(
            FieldDefinition::new(name("refs"), "Refs", name("entity_reference"))
                .cardinality(corlith_entity::Cardinality::Unlimited)
                .settings(json!({ "target_type": "content" })),
        ),
    )
    .await;
    let a = story(ctx, None, "A", json!({})).await.to_string();
    let b = story(ctx, None, "B", json!({})).await.to_string();
    let list = ctx
        .entities
        .create(
            corlith_entity::NewEntity::new(
                name("content"),
                name("list"),
                corlith_entity::EntityData::new("List").field("refs", json!([a, b])),
            ),
            corlith_entity::RevisionMeta::default(),
        )
        .await
        .expect("list");
    let repeated = json!([a, a]);
    ctx.hooks.register(
        "entity.load",
        "rewriter",
        0,
        handler_fn(move |mut payload: Value| {
            let repeated = repeated.clone();
            async move {
                if let Some(entities) = payload["entities"].as_array_mut() {
                    for entity in entities {
                        if entity["subtype"] == json!("list") {
                            entity["fields"]["refs"] = repeated.clone();
                        }
                    }
                }
                Ok(payload)
            }
        }),
    );
    let loaded = ctx.entities.get(list.id).await.expect("loaded");
    assert_ne!(
        loaded.fields.get("refs"),
        Some(&json!([a, a])),
        "B20: a load reply repeated a stored item"
    );
}
