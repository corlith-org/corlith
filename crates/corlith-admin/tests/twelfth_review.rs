//! Exploit tests for the twelfth security review through HTTP, on every backend.

mod common;

use std::net::{IpAddr, Ipv4Addr};

use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::User;
use corlith_db::Db;
use corlith_entity::{FieldDefinition, Subtype};
use corlith_kernel::AppContext;
use corlith_kernel::governance::Actor;
use corlith_kernel::media::{MEDIA_UPLOAD, NewUpload};
use corlith_media::{FileRecord, Visibility};
use serde_json::json;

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

async fn upload(ctx: &AppContext, account: &User) -> FileRecord {
    let who = ctx
        .access
        .principal_for(Some(account.id))
        .await
        .expect("principal");
    ctx.media
        .upload(
            ctx,
            &who,
            &Actor::principal(&who),
            Some(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 10))),
            NewUpload {
                filename: "picture.png".to_owned(),
                declared_type: None,
                visibility: Visibility::Private,
            },
            png().as_slice(),
        )
        .await
        .expect("uploaded")
}

/// C1: through the admin routes, an autosave naming another account's private image is
/// refused, and the live preview neither describes it nor signs a rendition URL for it.
#[corlith_db::test]
async fn c1_the_preview_never_describes_a_file_its_author_may_not_use(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|settings| {
            settings.media = serde_json::from_value(json!({
                "upload": { "max_bytes": 64 * 1024, "allowed_types": ["image/png"] },
                "renditions": [{ "name": "thumb", "operations": [{ "op": "scale", "width": 4 }] }],
            }))
            .expect("media settings");
        })
    })
    .await;
    let ctx = app.context();
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("story"), "Story")
                .with_field(FieldDefinition::new(name("image"), "Image", name("image")))
                .with_field(FieldDefinition::new(
                    name("body"),
                    "Body",
                    name("composition"),
                )),
        )
        .await
        .expect("subtype");
    role(
        ctx,
        "writer",
        &[
            "admin.access",
            "content.story.create",
            "content.story.edit_any",
            "content.view_published",
            "content.view_unpublished",
            "text.format.basic.use",
            MEDIA_UPLOAD,
        ],
    )
    .await;
    let owner = user(ctx, "owner", &["writer"]).await;
    let author_account = user(ctx, "author", &["writer"]).await;
    let private = upload(ctx, &owner).await;
    let own = upload(ctx, &author_account).await;
    let mut author = login(&app, "author").await;
    let base = "/admin/content/content/new/story";
    let refused = author
        .post_json(
            &format!("{base}/working-copy"),
            &json!({
                "title": "Draft",
                "published": false,
                "fields": { "body": { "parts": [{ "kind": "image", "id": "i", "file": private.id, "alt": "x" }] } },
                "entry_form": "default",
            }),
        )
        .await;
    assert_eq!(
        refused.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "C1: an autosave attached another account's private image: {}",
        refused.text()
    );
    let saved = author
        .post_json(
            &format!("{base}/working-copy"),
            &json!({
                "title": "Draft",
                "published": false,
                "fields": { "image": { "file_id": own.id, "alt": "A picture" } },
                "entry_form": "default",
            }),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    let preview = author.inertia_get(&format!("{base}/preview")).await;
    assert_eq!(preview.status, StatusCode::OK, "{}", preview.text());
    let text = preview.text();
    assert!(
        !text.contains(&private.id.to_string()),
        "C1: the preview described another account's private file"
    );
    assert!(
        preview.page().props["media"]
            .get(own.id.to_string())
            .is_some(),
        "the author's own file is previewed"
    );
}

/// C6, C12: the form says when a publish schedule was set on an earlier version (saving it
/// again binds it to the current one), and an unpublish time must follow the publish time.
#[corlith_db::test]
async fn c6_the_schedule_form_rebinds_a_stale_publish_and_orders_the_times(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("story"), "Story").with_field(FieldDefinition::new(
                name("summary"),
                "Summary",
                name("text"),
            )),
        )
        .await
        .expect("subtype");
    role(
        ctx,
        "writer",
        &[
            "admin.access",
            "content.story.create",
            "content.story.edit_any",
            "content.view_published",
            "content.view_unpublished",
            corlith_kernel::editorial::PUBLISHING_SCHEDULE,
        ],
    )
    .await;
    user(ctx, "alice", &["writer"]).await;
    let bob = user(ctx, "bob", &["writer"]).await;
    let item = corlith_kernel::text::as_site(ctx.entities.create(
        corlith_entity::NewEntity::new(
            name("content"),
            name("story"),
            corlith_entity::EntityData::new("Later"),
        ),
        corlith_entity::RevisionMeta::default(),
    ))
    .await
    .expect("story");
    let base = format!("/admin/content/content/{}", item.id);
    let edit = format!("{base}/edit");
    let mut alice = login(&app, "alice").await;
    let backwards = send(
        &mut alice,
        Method::PUT,
        &format!("{base}/schedule"),
        json!({ "publish_at": "2030-06-01T12:00", "unpublish_at": "2030-05-01T12:00", "revision_id": item.revision_id }),
        &edit,
    )
    .await;
    let errors = errors_after(&mut alice, &backwards, &edit).await;
    assert!(
        errors.get("unpublish_at").is_some(),
        "C12: an unpublish time before the publish time was accepted: {errors}"
    );
    let schedule = json!({ "publish_at": "2030-06-01T12:00", "unpublish_at": "", "revision_id": item.revision_id });
    let set = send(
        &mut alice,
        Method::PUT,
        &format!("{base}/schedule"),
        schedule.clone(),
        &edit,
    )
    .await;
    assert_redirect(&set, 303, &edit);
    let page = alice.inertia_get(&edit).await.page();
    assert_eq!(page.props["schedule"]["publish"]["current"], json!(true));
    // Bob changes the item: the publish is stale until the schedule is saved again.
    let bob = ctx
        .access
        .principal_for(Some(bob.id))
        .await
        .expect("principal");
    let stored = ctx.entities.get_raw(item.id).await.expect("item");
    ctx.entity_access
        .update(
            &bob,
            item.id,
            stored.revision_id,
            corlith_kernel::EntityEdit {
                title: "Bob's".into(),
                published: false,
                fields: serde_json::Map::new(),
            },
        )
        .await
        .expect("updated");
    let page = alice.inertia_get(&edit).await.page();
    assert_eq!(
        page.props["schedule"]["publish"]["current"],
        json!(false),
        "C6: the form did not say the publish was set on an earlier version"
    );
    // Saved again from the form as it is now (with the revision it shows).
    let mut schedule = schedule;
    schedule["revision_id"] = page.props["schedule"]["revision_id"].clone();
    let again = send(
        &mut alice,
        Method::PUT,
        &format!("{base}/schedule"),
        schedule,
        &edit,
    )
    .await;
    assert_redirect(&again, 303, &edit);
    let page = alice.inertia_get(&edit).await.page();
    assert_eq!(page.props["schedule"]["publish"]["current"], json!(true));
}
