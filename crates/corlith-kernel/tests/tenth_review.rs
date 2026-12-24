//! Exploit tests for the tenth security review, kernel side, on every backend.

use std::net::{IpAddr, Ipv4Addr};

use axum::http::{HeaderMap, Method};
use corlith_auth::{NewRole, NewUser, Principal, User};
use corlith_core::{Error, Identifier, Settings};
use corlith_db::Db;
use corlith_entity::{FieldDefinition, RevisionMeta, Subtype};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::media::{MEDIA_ADMINISTER, MEDIA_UPLOAD, NewUpload};
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use corlith_media::{FileRecord, Visibility};
use serde_json::{Map, json};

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

/// A grey RGB PNG of `width` × `height`.
fn png(width: u32, height: u32) -> Vec<u8> {
    use std::io::Write;
    let mut raw = Vec::new();
    for _ in 0..height {
        raw.push(0);
        raw.extend(std::iter::repeat_n(0x80_u8, width as usize * 3));
    }
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    zlib.write_all(&raw).expect("compressed");
    let idat = zlib.finish().expect("compressed");
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}

// -- the site -------------------------------------------------------------------------------

fn media_settings(settings: &mut Settings) {
    settings.media = serde_json::from_value(json!({
        "upload": { "max_bytes": 64 * 1024, "allowed_types": ["image/png", "text/plain"] },
        "renditions": [{ "name": "thumb", "operations": [{ "op": "scale", "width": 4 }] }],
    }))
    .expect("media settings");
}

async fn app(db: Db) -> App {
    AppBuilder::testing(db)
        .settings(media_settings)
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
            png(2, 2).as_slice(),
        )
        .await
        .expect("uploaded")
}

/// An `album` subtype with an image and a file field.
async fn albums(ctx: &AppContext) {
    let subtype = Subtype::new(name("content"), name("album"), "Album")
        .with_field(FieldDefinition::new(name("cover"), "Cover", name("image")))
        .with_field(FieldDefinition::new(
            name("attachment"),
            "Attachment",
            name("file"),
        ));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("subtype");
}

fn album(cover: &FileRecord, attachment: Option<&FileRecord>, published: bool) -> EntityEdit {
    let mut fields = Map::new();
    fields.insert(
        "cover".to_owned(),
        json!({ "file_id": cover.id, "alt": "A grey square" }),
    );
    if let Some(attachment) = attachment {
        fields.insert("attachment".to_owned(), json!({ "file_id": attachment.id }));
    }
    EntityEdit {
        title: "Album".to_owned(),
        published,
        fields,
    }
}

fn refused_as_foreign(result: &Result<corlith_entity::Entity, Error>) -> bool {
    matches!(result, Err(Error::Validation(errors))
        if errors.get("fields.attachment").iter().any(|m| m.contains("belongs to someone else")))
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

// -- A2 -------------------------------------------------------------------------------------

/// A2: the attach check compared the file's owner with the *entity's* owner. An editor who
/// may update any album but has no media permission attached the author's private file to
/// the author's published album, and every visitor could then fetch it. A new reference must
/// be authorised for the writer; a write with no author (a plugin's) may add none.
#[corlith_db::test]
async fn a2_an_editor_or_plugin_cannot_publish_another_users_private_file(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    albums(ctx).await;
    role(
        ctx,
        "author",
        &[
            MEDIA_UPLOAD,
            "content.album.create",
            "content.album.edit_own",
        ],
    )
    .await;
    role(ctx, "editor", &["content.album.edit_any"]).await;
    role(
        ctx,
        "librarian",
        &["content.album.edit_any", MEDIA_ADMINISTER],
    )
    .await;
    let alice = user(ctx, "alice", &["author"]).await;
    let alice = principal(ctx, Some(&alice)).await;
    let editor = user(ctx, "eddie", &["editor"]).await;
    let editor = principal(ctx, Some(&editor)).await;
    role(
        ctx,
        "uploading_editor",
        &["content.album.edit_any", MEDIA_UPLOAD],
    )
    .await;
    let uploader = user(ctx, "ursula", &["uploading_editor"]).await;
    let uploader = principal(ctx, Some(&uploader)).await;
    let librarian = user(ctx, "libby", &["librarian"]).await;
    let librarian = principal(ctx, Some(&librarian)).await;

    let cover = upload(ctx, &alice, Visibility::Public).await;
    let secret = upload(ctx, &alice, Visibility::Private).await;
    // The secret is in Alice's draft, which the editor can read.
    ctx.entity_access
        .create(
            &alice,
            name("content"),
            name("album"),
            album(&cover, Some(&secret), false),
        )
        .await
        .expect("draft");
    let published = ctx
        .entity_access
        .create(
            &alice,
            name("content"),
            name("album"),
            album(&cover, None, true),
        )
        .await
        .expect("published");

    // The editor attaches it to Alice's published album: refused.
    let attached = ctx
        .entity_access
        .update(
            &editor,
            published.id,
            published.revision_id,
            album(&cover, Some(&secret), true),
        )
        .await;
    assert!(
        refused_as_foreign(&attached),
        "A2: an editor attached another user's private file: {attached:?}"
    );
    // A plugin's host write (no author) is refused the same way.
    let stored = ctx.entities.get_raw(published.id).await.expect("stored");
    let mut data = stored.data();
    data.fields
        .insert("attachment".to_owned(), json!({ "file_id": secret.id }));
    let plugin_write = ctx
        .entities
        .update(
            published.id,
            stored.revision_id,
            data,
            RevisionMeta::new(None, "plugin"),
        )
        .await;
    assert!(
        refused_as_foreign(&plugin_write),
        "A2: a write with no author attached a private file: {plugin_write:?}"
    );
    let fetched = anonymous_fetch(ctx, &secret).await;
    assert!(
        matches!(fetched, Err(Error::NotFound(_))),
        "A2: the private file became public: {fetched:?}"
    );

    // What stays allowed: the editor keeps references already stored (the cover is Alice's),
    let kept = ctx
        .entity_access
        .update(
            &editor,
            published.id,
            published.revision_id,
            EntityEdit {
                title: "Renamed".to_owned(),
                ..album(&cover, None, true)
            },
        )
        .await
        .expect("an editor keeps the stored references");
    // and puts a new upload of her own on Alice's item, which shows it from then on:
    let own = upload(ctx, &uploader, Visibility::Private).await;
    let kept = ctx
        .entity_access
        .update(
            &uploader,
            published.id,
            kept.revision_id,
            album(&cover, Some(&own), true),
        )
        .await
        .expect("an editor attaches her own upload");
    anonymous_fetch(ctx, &own)
        .await
        .expect("the published item shows it");
    // a media administrator attaches anyone's file, and the owner attaches her own.
    let by_librarian = ctx
        .entity_access
        .update(
            &librarian,
            published.id,
            kept.revision_id,
            album(&cover, Some(&secret), true),
        )
        .await
        .expect("a media administrator attaches it");
    ctx.entity_access
        .update(
            &alice,
            published.id,
            by_librarian.revision_id,
            album(&cover, Some(&secret), true),
        )
        .await
        .expect("the owner keeps it");
}

// -- A3, A4 ---------------------------------------------------------------------------------

/// A `load` handler (as a plugin with `entity:write` may install) that rewrites `field` of
/// every loaded entity to `value`.
fn rewrite_on_load(ctx: &AppContext, field: &'static str, value: serde_json::Value) {
    ctx.hooks.register(
        "entity.load",
        "rewriter",
        0,
        corlith_core::handler_fn(move |mut payload: serde_json::Value| {
            let value = value.clone();
            async move {
                if let Some(entities) = payload["entities"].as_array_mut() {
                    for entity in entities {
                        entity["fields"][field] = value.clone();
                    }
                }
                Ok(payload)
            }
        }),
    );
}

/// A3: a load handler named a private file of another user in an image field; the page
/// described it (name, size, dimensions) and signed rendition URLs for it. Load replies may keep
/// or hide stored file references, never introduce one.
#[corlith_db::test]
async fn a3_a_load_hook_cannot_put_a_private_file_on_a_page(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    albums(ctx).await;
    role(
        ctx,
        "author",
        &[
            MEDIA_UPLOAD,
            "content.album.create",
            "content.album.edit_own",
        ],
    )
    .await;
    let alice = user(ctx, "alice", &["author"]).await;
    let alice = principal(ctx, Some(&alice)).await;
    let victim = user(ctx, "victim", &["author"]).await;
    let victim = principal(ctx, Some(&victim)).await;
    let cover = upload(ctx, &alice, Visibility::Public).await;
    let secret = upload(ctx, &victim, Visibility::Private).await;
    let item = ctx
        .entity_access
        .create(
            &alice,
            name("content"),
            name("album"),
            album(&cover, None, true),
        )
        .await
        .expect("album");
    rewrite_on_load(ctx, "cover", json!({ "file_id": secret.id, "alt": "x" }));
    let loaded = ctx.entities.get(item.id).await.expect("loaded");
    let shown = loaded.fields.get("cover").cloned();
    assert_ne!(
        shown.as_ref().and_then(|cover| cover.get("file_id")),
        Some(&json!(secret.id.to_string())),
        "A3: a load hook put another file in the field: {shown:?}"
    );
    let subtype = ctx
        .subtypes
        .get(&name("content"), &name("album"))
        .await
        .expect("subtype");
    let media = ctx
        .media
        .page_media(&subtype, &loaded.fields)
        .await
        .expect("media");
    assert!(
        !media.files.contains_key(&secret.id.to_string()),
        "A3: the page describes and signs the private file"
    );
}

/// A4: a load handler replaced a stored plain-text value with markup in a wider format; it
/// was rendered as if an author had written it. Load replies may hide formatted text, not
/// change its text or its format.
#[corlith_db::test]
async fn a4_a_load_hook_cannot_author_formatted_text(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let subtype = Subtype::new(name("content"), name("note"), "Note").with_field(
        FieldDefinition::new(name("body"), "Body", name("formatted_text")),
    );
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("subtype");
    let admin = user(ctx, "root", &["administrator"]).await;
    let admin = principal(ctx, Some(&admin)).await;
    let mut fields = Map::new();
    fields.insert(
        "body".to_owned(),
        json!({ "value": "hello", "format": "plain" }),
    );
    let item = ctx
        .entity_access
        .create(
            &admin,
            name("content"),
            name("note"),
            EntityEdit {
                title: "Note".to_owned(),
                published: true,
                fields,
            },
        )
        .await
        .expect("note");
    rewrite_on_load(
        ctx,
        "body",
        json!({ "value": "<b>x</b>", "format": "rich" }),
    );
    let loaded = ctx.entities.get(item.id).await.expect("loaded");
    let body = loaded.fields.get("body");
    assert!(
        body.is_none() || body == Some(&json!({ "value": "hello", "format": "plain" })),
        "A4: a load hook authored formatted text: {body:?}"
    );
}

// -- A9 -------------------------------------------------------------------------------------

/// A body that sends 1 KiB and then nothing, ever.
struct Stalling {
    sent: bool,
}

impl tokio::io::AsyncRead for Stalling {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        if self.sent {
            return std::task::Poll::Pending;
        }
        self.sent = true;
        buf.put_slice(&[b'a'; 1024]);
        std::task::Poll::Ready(Ok(()))
    }
}

/// A9: an upload held its slot for as long as its body kept the connection open, so a few
/// trickling clients held every slot. A body that stalls is cut off after the idle timeout,
/// and its slot comes free.
#[corlith_db::test]
async fn a9_a_stalled_upload_body_gives_its_slot_back(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "uploader", &[MEDIA_UPLOAD]).await;
    let who = user(ctx, "uploader", &["uploader"]).await;
    let who = principal(ctx, Some(&who)).await;
    let started = std::time::Instant::now();
    let upload = tokio::spawn({
        let ctx = ctx.clone();
        async move {
            ctx.media
                .upload(
                    &ctx,
                    &who,
                    &Actor::principal(&who),
                    Some(CLIENT),
                    NewUpload {
                        filename: "slow.txt".to_owned(),
                        declared_type: None,
                        visibility: Visibility::Public,
                    },
                    Stalling { sent: false },
                )
                .await
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(ctx.media.slots().in_use(), 1, "the upload holds a slot");
    let limit = corlith_media::upload::UPLOAD_IDLE_TIMEOUT + std::time::Duration::from_secs(10);
    let outcome = tokio::time::timeout(limit, upload)
        .await
        .expect("A9: a stalled upload was not cut off")
        .expect("joins");
    assert!(
        matches!(&outcome, Err(Error::Validation(errors))
            if errors.get("file").iter().any(|m| m.contains("too slow"))),
        "{outcome:?}"
    );
    assert!(started.elapsed() >= corlith_media::upload::UPLOAD_IDLE_TIMEOUT);
    assert_eq!(
        ctx.media.slots().in_use(),
        0,
        "A9: the slot was not given back"
    );
}
