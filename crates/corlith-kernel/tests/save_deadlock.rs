//! Thirty-third review Z5, through the site's own save path (thirty-fourth review: the media
//! test drove the recording directly). Two notes naming the same newly uploaded file are saved
//! at once; each save's recording of the files its note names is held after it added its
//! reference, until the other has added its own. Before Z5 the two saves deadlocked on MySQL
//! and MariaDB and one failed; the file's row is now locked before any reference is added, and
//! a save that still loses a lock conflict is run again. Both saves succeed, each in one run of
//! its write transaction (so the lock, not the retry, is what holds), the file is permanent and
//! named twice. (Its own binary: the hold is process-wide.)

use std::sync::Arc;
use std::time::Duration;

use corlith_auth::{NewRole, NewUser};
use corlith_core::Identifier;
use corlith_db::Db;
use corlith_entity::{FieldDefinition, Subtype};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::media::{MEDIA_UPLOAD, NewUpload};
use corlith_kernel::{AppBuilder, EntityEdit};
use corlith_media::{FileStatus, Visibility};
use serde_json::{Map, json};

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

/// A 2 × 2 grey PNG.
fn png() -> Vec<u8> {
    use std::io::Write;
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&u32::try_from(data.len()).expect("small").to_be_bytes());
        let mut typed = kind.to_vec();
        typed.extend_from_slice(data);
        let mut crc = 0xffff_ffff_u32;
        for byte in &typed {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        out.extend_from_slice(&typed);
        out.extend_from_slice(&(!crc).to_be_bytes());
    }
    let mut raw = Vec::new();
    for _ in 0..2 {
        raw.push(0);
        raw.extend([128; 6]);
    }
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    zlib.write_all(&raw).expect("compressed");
    let idat = zlib.finish().expect("compressed");
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 2, 8, 2, 0, 0, 0]);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}

#[corlith_db::test]
async fn z5_two_notes_naming_one_new_file_saved_at_once_both_succeed(db: Db) {
    let app = AppBuilder::testing(db)
        .settings(|settings| {
            settings.media = serde_json::from_value(json!({
                "upload": { "max_bytes": 64 * 1024, "allowed_types": ["image/png"] },
            }))
            .expect("media settings");
        })
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("note"), "Note").with_field(FieldDefinition::new(
                name("cover"),
                "Cover",
                name("image"),
            )),
        )
        .await
        .expect("subtype");
    governance::create_role(
        ctx,
        &Actor::testing_operator(),
        NewRole {
            name: "writer".to_owned(),
            label: "Writer".to_owned(),
            position: 0,
            is_admin: false,
        },
    )
    .await
    .expect("role");
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            "writer",
            ["content.note.create", MEDIA_UPLOAD],
        )
        .await
        .expect("grants");
    let user = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new("wendy", "wendy@example.com", "correct horse battery staple"),
        )
        .await
        .expect("user");
    ctx.users
        .assign_roles(&corlith_auth::testing::authorized(), user.id, ["writer"])
        .await
        .expect("roles");
    let writer = ctx
        .access
        .principal_for(Some(user.id))
        .await
        .expect("principal");
    let file = ctx
        .media
        .upload(
            ctx,
            &writer,
            &Actor::principal(&writer),
            None,
            NewUpload {
                filename: "picture.png".to_owned(),
                declared_type: None,
                visibility: Visibility::Public,
            },
            &png()[..],
        )
        .await
        .expect("uploaded");
    assert_eq!(file.status, FileStatus::Temporary);

    corlith_media::files::testing::hold_after_references(Some((
        Arc::new(tokio::sync::Barrier::new(2)),
        Duration::from_secs(2),
    )));
    let note = || {
        let mut fields = Map::new();
        fields.insert(
            "cover".to_owned(),
            json!({ "file_id": file.id, "alt": "Grey" }),
        );
        ctx.entity_access.create(
            &writer,
            name("content"),
            name("note"),
            EntityEdit {
                title: "Note".to_owned(),
                published: true,
                fields,
            },
        )
    };
    let recorded_before = corlith_media::files::testing::recordings();
    let (first, second) = tokio::join!(note(), note());
    corlith_media::files::testing::hold_after_references(None);
    // Thirty-fifth review: the retry would rescue a save that lost a deadlock, so the outcome
    // alone does not prove the lock. Each save's write transaction ran exactly once: neither
    // lost a lock conflict. (Discriminates on MySQL and MariaDB, where the saves deadlocked;
    // PostgreSQL's foreign key lock does not conflict with the update, and SQLite has one
    // writer.)
    assert_eq!(
        corlith_media::files::testing::recordings() - recorded_before,
        2,
        "a save was run again after a lock conflict"
    );
    assert!(
        first.is_ok() && second.is_ok(),
        "a save failed: {first:?} {second:?}"
    );
    let files = ctx.media.files();
    let covers = files
        .references(file.id)
        .await
        .expect("read")
        .into_iter()
        .filter(|reference| reference.field_name == "cover")
        .count();
    assert_eq!(covers, 2, "each note's cover names the file");
    assert_eq!(
        files.get(file.id).await.expect("read").status,
        FileStatus::Permanent
    );
}
