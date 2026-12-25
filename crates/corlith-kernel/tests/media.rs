//! Files and media wired into the kernel, on every backend: who may upload (a restricted
//! permission never held by the broad built-in roles), the upload slots keyed on the account
//! and the client (eighth review Y5), every hostile class through the crate's pipeline,
//! private files and their access checks, signed URLs, usage and deletion, audit records,
//! the `file.scan` veto, image renditions through the jobs system, the settings checks, the
//! object-store backend and same-site images in rich text.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

use axum::http::{HeaderMap, Method};
use corlith_auth::{ANONYMOUS_ROLE, AUTHENTICATED_ROLE, NewRole, NewUser, Principal, User};
use corlith_core::{Error, HookBus, Identifier, Settings, Text, handler_fn, msg};
use corlith_db::Db;
use corlith_entity::{FieldDefinition, FormattedText, Subtype};
use corlith_jobs::JobFilter;
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::{self, Actor, AuditQuery, audit_log};
use corlith_kernel::jobs::Job;
use corlith_kernel::media::{
    self, DELETE_ACTION, MEDIA_ADMINISTER, MEDIA_UPLOAD, NewUpload, UPLOAD_ACTION,
};
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use corlith_media::admission::UPLOADER_BUSY;
use corlith_media::{ClientKey, FileRecord, UploadPolicy, Visibility};
use corlith_plugin::hook_policy::{
    Classification, Data, Effect, FAILURE_TABLE, Failure, OnFailure,
};
use serde_json::{Map, Value, json};

const PASSWORD: &str = "correct horse battery staple";

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

// -- images, built by hand (no image library needed) -------------------------------------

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

/// A grey RGB PNG of `width` × `height` whose header claims `claimed` (for bombs).
fn png_claiming(width: u32, height: u32, claimed: (u32, u32)) -> Vec<u8> {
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
    ihdr.extend_from_slice(&claimed.0.to_be_bytes());
    ihdr.extend_from_slice(&claimed.1.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn png(width: u32, height: u32) -> Vec<u8> {
    png_claiming(width, height, (width, height))
}

const SVG_SCRIPT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><script>alert(1)</script><rect width="10" height="10"/></svg>"#;
const SVG_EVENT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" onload="alert(1)"><rect width="10" height="10"/></svg>"#;
const SVG_CLEAN: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="red"/></svg>"#;

// -- the site -------------------------------------------------------------------------------

/// Uploads may also be SVG here (checked strictly; served as an attachment).
fn media_settings(settings: &mut Settings) {
    settings.media = serde_json::from_value(json!({
        "upload": {
            "max_bytes": 64 * 1024,
            "allowed_types": ["image/png", "image/jpeg", "image/svg+xml", "text/plain", "application/pdf"],
        },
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

async fn upload_as(
    ctx: &AppContext,
    who: &Principal,
    filename: &str,
    declared: Option<&str>,
    visibility: Visibility,
    bytes: &[u8],
) -> Result<FileRecord, Error> {
    ctx.media
        .upload(
            ctx,
            who,
            &Actor::principal(who),
            Some(CLIENT),
            NewUpload {
                filename: filename.to_owned(),
                declared_type: declared.map(str::to_owned),
                visibility,
            },
            bytes,
        )
        .await
}

async fn stored_bytes(ctx: &AppContext, file: &FileRecord) -> Vec<u8> {
    let response = ctx
        .media
        .media()
        .server
        .serve_authorized(file.id, &Method::GET, &HeaderMap::new())
        .await
        .expect("served");
    axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body")
        .to_vec()
}

fn field_errors(error: &Error, field: &str) -> String {
    match error {
        Error::Validation(errors) => errors.get(field).join("; "),
        other => panic!("expected validation errors on {field}, got {other:?}"),
    }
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

fn album(cover: &FileRecord, published: bool) -> EntityEdit {
    let mut fields = Map::new();
    fields.insert(
        "cover".to_owned(),
        json!({ "file_id": cover.id, "alt": "A grey square" }),
    );
    EntityEdit {
        title: "Album".to_owned(),
        published,
        fields,
    }
}

// -- permissions ---------------------------------------------------------------------------

#[corlith_db::test]
async fn uploading_is_for_trusted_roles_only(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    for id in [MEDIA_UPLOAD, MEDIA_ADMINISTER] {
        let declared = ctx.permissions.get(id).expect("declared");
        assert!(declared.restricted, "{id} is restricted");
        // Never to the broad built-in roles, whoever asks and whatever is confirmed.
        for role in [ANONYMOUS_ROLE, AUTHENTICATED_ROLE] {
            let refused = governance::grant(ctx, &Actor::testing_operator(), role, id, true)
                .await
                .expect_err("refused");
            let message = field_errors(&refused, "permissions");
            assert!(
                message
                    .contains(&Text::from(msg!("kernel-governance-trusted-roles-only")).current())
                    || message.contains(governance::ANONYMOUS_RESTRICTED),
                "{role}/{id}: {message}"
            );
        }
        let refused = governance::save_grants(
            ctx,
            &Actor::testing_operator(),
            [(AUTHENTICATED_ROLE.to_owned(), vec![id.to_owned()])].into(),
            true,
            &[],
        )
        .await
        .expect_err("refused");
        assert!(format!("{refused:?}").contains("never to every signed-in user"));
    }
    assert!(
        ctx.roles
            .permissions_of(AUTHENTICATED_ROLE)
            .await
            .expect("grants")
            .iter()
            .all(|id| !id.starts_with("media."))
    );

    // An account holding only the implicit `authenticated` role — what a self-registered
    // account is — cannot upload, and nothing is stored or held.
    let member = user(ctx, "member", &[]).await;
    let member = principal(ctx, Some(&member)).await;
    let refused = upload_as(ctx, &member, "a.png", None, Visibility::Public, &png(2, 2))
        .await
        .expect_err("refused");
    assert!(matches!(refused, Error::AccessDenied(_)), "{refused:?}");
    let anonymous = principal(ctx, None).await;
    let refused = upload_as(
        ctx,
        &anonymous,
        "a.png",
        None,
        Visibility::Public,
        &png(2, 2),
    )
    .await
    .expect_err("refused");
    assert!(matches!(refused, Error::Unauthenticated), "{refused:?}");
    assert_eq!(
        ctx.media
            .files()
            .list(None, 0, 10)
            .await
            .expect("list")
            .total,
        0
    );
    assert_eq!(ctx.media.slots().in_use(), 0);

    // A role an administrator assigns may hold it.
    governance::create_role(
        ctx,
        &Actor::testing_operator(),
        NewRole {
            name: "editor".to_owned(),
            label: "Editor".to_owned(),
            position: 0,
            is_admin: false,
        },
    )
    .await
    .expect("role");
    governance::grant(
        ctx,
        &Actor::testing_operator(),
        "editor",
        MEDIA_UPLOAD,
        false,
    )
    .await
    .expect("granted to a trusted role");
    let editor = user(ctx, "editor", &["editor"]).await;
    let editor = principal(ctx, Some(&editor)).await;
    upload_as(ctx, &editor, "a.png", None, Visibility::Public, &png(2, 2))
        .await
        .expect("uploaded");

    // A grant made behind the gate's back is revoked at the next check (startup runs it).
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            AUTHENTICATED_ROLE,
            [MEDIA_UPLOAD],
        )
        .await
        .expect("raw grant");
    let revoked = governance::revoke_forbidden_grants(ctx, &Actor::testing_system())
        .await
        .expect("revoked");
    assert_eq!(revoked, [MEDIA_UPLOAD]);
    let log = audit_log(
        ctx,
        &AuditQuery {
            action: Some("role.grants.forbidden".to_owned()),
            limit: 10,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit");
    assert!(
        log.entries
            .iter()
            .any(|entry| entry.target == AUTHENTICATED_ROLE)
    );
}

// -- upload slots (eighth review Y5) ---------------------------------------------------------

#[corlith_db::test]
async fn y5_uploads_are_bounded_per_account_and_per_client(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "editor", &[MEDIA_UPLOAD]).await;
    let one = user(ctx, "one", &["editor"]).await;
    let two = user(ctx, "two", &["editor"]).await;
    let first = principal(ctx, Some(&one)).await;
    let second = principal(ctx, Some(&two)).await;
    let limits = ctx.media.slots().limits();
    // One client never holds every signed-in image slot.
    let image_users = ctx.media.media().service.image_work().limits().users;
    assert!(limits.per_client < image_users.max(2), "{limits:?}");

    // The account's slots are in use: its next upload is refused before anything is read.
    let held: Vec<_> = (0..limits.per_account)
        .map(|n| {
            ctx.media
                .slots()
                .acquire(
                    one.id,
                    ClientKey::from_ip(IpAddr::V4(Ipv4Addr::new(198, 51, 100, n as u8))),
                    false,
                )
                .expect("slot")
        })
        .collect();
    let refused = upload_as(ctx, &first, "a.png", None, Visibility::Public, &png(2, 2))
        .await
        .expect_err("busy");
    assert!(
        matches!(&refused, Error::Conflict(message) if message == UPLOADER_BUSY),
        "{refused:?}"
    );
    drop(held);

    // The client's slots are in use by other accounts: another account from the same
    // address is refused too; the slots are keyed on the resolved client address.
    let held: Vec<_> = (0..limits.per_client)
        .map(|n| {
            ctx.media
                .slots()
                .acquire(
                    uuid::Uuid::from_u128(1000 + n as u128),
                    ClientKey::from_ip(CLIENT),
                    false,
                )
                .expect("slot")
        })
        .collect();
    let refused = upload_as(ctx, &second, "a.png", None, Visibility::Public, &png(2, 2))
        .await
        .expect_err("busy");
    assert!(
        matches!(&refused, Error::Conflict(message) if message == UPLOADER_BUSY),
        "{refused:?}"
    );
    drop(held);
    upload_as(ctx, &second, "a.png", None, Visibility::Public, &png(2, 2))
        .await
        .expect("free again");
    assert_eq!(ctx.media.slots().in_use(), 0, "every slot came back");
}

// -- the pipeline against hostile files ------------------------------------------------------

#[corlith_db::test]
async fn every_hostile_class_is_refused_or_neutralised(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "editor", &[MEDIA_UPLOAD]).await;
    let editor = user(ctx, "editor", &["editor"]).await;
    let editor = principal(ctx, Some(&editor)).await;
    let refused = |result: Result<FileRecord, Error>, why: &str| {
        let error = result.expect_err(why);
        let message = field_errors(&error, "file");
        assert!(!message.is_empty(), "{why}");
        message
    };

    // Mismatched type: PNG bytes named or declared as something else.
    let message = refused(
        upload_as(
            ctx,
            &editor,
            "photo.jpg",
            None,
            Visibility::Public,
            &png(2, 2),
        )
        .await,
        "extension",
    );
    assert!(message.contains("does not match"), "{message}");
    refused(
        upload_as(
            ctx,
            &editor,
            "photo.png",
            Some("image/jpeg"),
            Visibility::Public,
            &png(2, 2),
        )
        .await,
        "declared type",
    );
    // Active content and executables are never accepted, whatever they are called.
    for (filename, bytes) in [
        (
            "page.png",
            b"<!DOCTYPE html><html><script>alert(1)</script></html>".to_vec(),
        ),
        (
            "notes.txt",
            b"<html><body onload=alert(1)>hi</body></html>".to_vec(),
        ),
        (
            "tool.png",
            b"MZ\x90\x00\x03\x00\x00\x00\x04\x00\x00\x00\xff\xff".to_vec(),
        ),
        ("page.html", b"<html></html>".to_vec()),
    ] {
        refused(
            upload_as(ctx, &editor, filename, None, Visibility::Public, &bytes).await,
            filename,
        );
    }
    // SVG with script or event handlers: refused (only a strict allow-list passes).
    for svg in [SVG_SCRIPT, SVG_EVENT] {
        let message = refused(
            upload_as(
                ctx,
                &editor,
                "logo.svg",
                None,
                Visibility::Public,
                svg.as_bytes(),
            )
            .await,
            "svg",
        );
        assert!(message.contains("SVG"), "{message}");
    }
    // Oversized, and a decompression bomb (the header claims 60 000 × 60 000 pixels).
    let message = refused(
        upload_as(
            ctx,
            &editor,
            "big.txt",
            None,
            Visibility::Public,
            &vec![b'a'; 64 * 1024 + 1],
        )
        .await,
        "size",
    );
    assert!(message.contains("at most 64 KB"), "{message}");
    refused(
        upload_as(
            ctx,
            &editor,
            "bomb.png",
            None,
            Visibility::Public,
            &png_claiming(4, 4, (60_000, 60_000)),
        )
        .await,
        "bomb",
    );
    assert_eq!(
        ctx.media
            .files()
            .list(None, 0, 10)
            .await
            .expect("list")
            .total,
        0
    );

    // A polyglot (a PNG carrying HTML after its end) is re-encoded: the trailer is gone.
    let mut polyglot = png(3, 3);
    polyglot.extend_from_slice(b"<html><script>alert(1)</script></html>");
    let file = upload_as(
        ctx,
        &editor,
        "poly.png",
        None,
        Visibility::Public,
        &polyglot,
    )
    .await
    .expect("an image");
    assert_eq!(file.mime, "image/png");
    let bytes = stored_bytes(ctx, &file).await;
    assert!(!bytes.windows(7).any(|w| w == b"<script"), "neutralised");

    // Path traversal and double extensions: the name is only ever a display name, and the
    // storage key is generated from the id.
    let file = upload_as(
        ctx,
        &editor,
        "../../../etc/passwd.png",
        None,
        Visibility::Public,
        &png(2, 2),
    )
    .await
    .expect("stored under a generated key");
    assert!(
        !file.filename.contains('/') && !file.filename.contains(".."),
        "{}",
        file.filename
    );
    assert_eq!(
        file.storage_key.as_str(),
        corlith_media::StorageKey::original(file.id).as_str()
    );
    let file = upload_as(
        ctx,
        &editor,
        "shell.php.png",
        None,
        Visibility::Public,
        &png(2, 2),
    )
    .await
    .expect("a PNG is a PNG");
    assert_eq!(file.mime, "image/png", "served as what it is, never as PHP");
    refused(
        upload_as(
            ctx,
            &editor,
            "image.png.html",
            None,
            Visibility::Public,
            &png(2, 2),
        )
        .await,
        "the last extension counts",
    );

    // A clean SVG is accepted, and always served as an attachment in a sandbox.
    let file = upload_as(
        ctx,
        &editor,
        "logo.svg",
        None,
        Visibility::Public,
        SVG_CLEAN.as_bytes(),
    )
    .await
    .expect("clean svg");
    let response = ctx
        .media
        .serve(
            ctx,
            &principal(ctx, None).await,
            file.id,
            &Method::GET,
            &HeaderMap::new(),
            None,
        )
        .await
        .expect("served");
    let headers = response.headers();
    assert!(
        headers["content-disposition"]
            .to_str()
            .expect("ascii")
            .starts_with("attachment")
    );
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(
        headers["content-security-policy"],
        "default-src 'none'; sandbox"
    );
}

// -- the scan hook -----------------------------------------------------------------------------

#[corlith_db::test]
async fn file_scan_is_a_veto_hook(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    // For plugins: a veto, open data (the payload carries no account or name), every
    // failure refuses; other `file.*` hooks belong to no plugin.
    let policy = corlith_kernel::plugins::kernel_hook_policy(
        ["media"],
        &corlith_kernel::paths::RoutedTypes::default(),
    );
    let plugin = name("scanner");
    match policy.classify(&plugin, corlith_media::HOOK_SCAN) {
        Classification::Class(class) => {
            assert_eq!(class.data, Data::Open);
            assert_eq!(class.effect, Effect::Veto);
            let rule = class.failure_rule(corlith_media::HOOK_SCAN, true);
            for failure in Failure::ALL {
                assert_eq!(rule.outcome(failure), OnFailure::Veto, "{failure:?}");
            }
        }
        other => panic!("file.scan is not classified: {other:?}"),
    }
    assert!(FAILURE_TABLE.iter().any(|row| row.class == "veto"));
    assert!(
        policy
            .problem(&name("file"), "file.other", &Default::default())
            .is_some()
    );

    role(ctx, "editor", &[MEDIA_UPLOAD]).await;
    let editor = user(ctx, "editor", &["editor"]).await;
    let editor = principal(ctx, Some(&editor)).await;
    // A handler that refuses, and one that fails: either refuses the upload, and the
    // other handler's "clean" cannot clear it.
    ctx.hooks.register(
        corlith_media::HOOK_SCAN,
        "clean_scanner",
        0,
        handler_fn(|payload: Value| async move { Ok(payload) }),
    );
    ctx.hooks.register(
        corlith_media::HOOK_SCAN,
        "strict_scanner",
        1,
        handler_fn(|payload: Value| async move {
            assert!(payload.get("owner_id").is_none() && payload.get("filename").is_none());
            if payload["size"].as_u64() == Some(5) {
                Ok(json!({ "verdict": "infected", "reason": "test signature" }))
            } else if payload["size"].as_u64() == Some(6) {
                Err(Error::plugin("scanner crashed"))
            } else {
                Ok(payload)
            }
        }),
    );
    let message = field_errors(
        &upload_as(ctx, &editor, "a.txt", None, Visibility::Public, b"virus")
            .await
            .expect_err("infected"),
        "file",
    );
    assert!(message.contains("test signature"), "{message}");
    let message = field_errors(
        &upload_as(ctx, &editor, "a.txt", None, Visibility::Public, b"crash!")
            .await
            .expect_err("failed scan"),
        "file",
    );
    assert!(message.contains("unavailable"), "{message}");
    upload_as(
        ctx,
        &editor,
        "a.txt",
        None,
        Visibility::Public,
        b"fine text",
    )
    .await
    .expect("clean");
}

// -- private files ---------------------------------------------------------------------------

async fn served(
    ctx: &AppContext,
    who: &Principal,
    file: &FileRecord,
    query: Option<&str>,
) -> Result<axum::response::Response, Error> {
    ctx.media
        .serve(ctx, who, file.id, &Method::GET, &HeaderMap::new(), query)
        .await
}

#[corlith_db::test]
async fn private_files_are_served_only_to_whom_may_see_them(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    albums(ctx).await;
    role(
        ctx,
        "editor",
        &[
            MEDIA_UPLOAD,
            "content.album.create",
            "content.album.edit_own",
        ],
    )
    .await;
    let alice = user(ctx, "alice", &["editor"]).await;
    let bob = user(ctx, "bob", &["editor"]).await;
    let alice = principal(ctx, Some(&alice)).await;
    let bob = principal(ctx, Some(&bob)).await;
    let anonymous = principal(ctx, None).await;
    let admin = user(ctx, "root", &["administrator"]).await;
    let admin = principal(ctx, Some(&admin)).await;

    let public = upload_as(ctx, &alice, "pub.png", None, Visibility::Public, &png(2, 2))
        .await
        .expect("public");
    let response = served(ctx, &anonymous, &public, None)
        .await
        .expect("public");
    assert!(
        response.headers()["cache-control"]
            .to_str()
            .expect("ascii")
            .starts_with("public, max-age=")
    );
    assert!(
        response.headers()["content-disposition"]
            .to_str()
            .expect("ascii")
            .starts_with("inline")
    );

    let private = upload_as(
        ctx,
        &alice,
        "secret.png",
        None,
        Visibility::Private,
        &png(2, 3),
    )
    .await
    .expect("private");
    // Nobody else sees it: told it does not exist.
    for who in [&anonymous, &bob] {
        let refused = served(ctx, who, &private, None).await.expect_err("hidden");
        assert!(matches!(refused, Error::NotFound(_)), "{refused:?}");
    }
    // The owner and administrators do, never cacheable by anyone but the browser.
    for who in [&alice, &admin] {
        let response = served(ctx, who, &private, None).await.expect("allowed");
        let headers = response.headers();
        assert_eq!(headers["cache-control"], "private, no-store");
        assert_eq!(headers["x-content-type-options"], "nosniff");
        assert_eq!(
            headers["content-security-policy"],
            "default-src 'none'; sandbox"
        );
    }
    // A signed, expiring URL works for anyone; a tampered one does not.
    let query = ctx
        .media
        .media()
        .server
        .signed_query(&private, chrono::Utc::now() + chrono::TimeDelta::minutes(5))
        .expect("signed");
    served(ctx, &anonymous, &private, Some(&query))
        .await
        .expect("signed");
    let other = if query.ends_with('x') { 'y' } else { 'x' };
    let tampered = format!("{}{other}", &query[..query.len() - 1]);
    assert!(
        served(ctx, &anonymous, &private, Some(&tampered))
            .await
            .is_err()
    );

    // Whoever may view an entity that shows it may see it: a draft only its author, a
    // published album everyone.
    let draft = ctx
        .entity_access
        .create(
            &alice,
            name("content"),
            name("album"),
            album(&private, false),
        )
        .await
        .expect("draft");
    assert!(served(ctx, &bob, &private, None).await.is_err());
    ctx.entity_access
        .update(&alice, draft.id, draft.revision_id, album(&private, true))
        .await
        .expect("published");
    served(ctx, &bob, &private, None)
        .await
        .expect("bob may view the album");
    served(ctx, &anonymous, &private, None)
        .await
        .expect("so may visitors");

    // Its page view lists the file and marks the page uncacheable.
    let subtype = ctx
        .subtypes
        .get(&name("content"), &name("album"))
        .await
        .expect("subtype");
    let entity = ctx.entities.get(draft.id).await.expect("entity");
    let page = ctx
        .media
        .page_media(&subtype, &entity.fields)
        .await
        .expect("media");
    assert!(page.private);
    assert!(!page.metadata().is_cacheable());
    let view = &page.files[&private.id.to_string()];
    assert_eq!(view["url"], format!("/files/{}", private.id));
    let thumb = view["renditions"]["thumb"]
        .as_str()
        .expect("a signed rendition URL");
    assert!(
        thumb.contains("expires="),
        "private renditions expire: {thumb}"
    );
}

// -- usage, deletion and audit ---------------------------------------------------------------

#[corlith_db::test]
async fn files_in_use_are_kept_and_every_change_is_audited(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    albums(ctx).await;
    role(
        ctx,
        "editor",
        &[
            MEDIA_UPLOAD,
            "content.album.create",
            "content.album.edit_own",
            "content.album.delete_own",
        ],
    )
    .await;
    let alice = user(ctx, "alice", &["editor"]).await;
    let bob = user(ctx, "bob", &["editor"]).await;
    let alice = principal(ctx, Some(&alice)).await;
    let bob = principal(ctx, Some(&bob)).await;
    let cover = upload_as(
        ctx,
        &alice,
        "cover.png",
        None,
        Visibility::Public,
        &png(4, 4),
    )
    .await
    .expect("uploaded");
    let spare = upload_as(
        ctx,
        &alice,
        "spare.png",
        None,
        Visibility::Public,
        &png(5, 5),
    )
    .await
    .expect("uploaded");
    // Refused uploads are audited too.
    let _ = upload_as(ctx, &alice, "x.jpg", None, Visibility::Public, &png(2, 2)).await;

    // Image fields need alt text, and only one's own (or unowned) uploads can be attached.
    let mut fields = Map::new();
    fields.insert("cover".to_owned(), json!({ "file_id": cover.id }));
    let refused = ctx
        .entity_access
        .create(
            &alice,
            name("content"),
            name("album"),
            EntityEdit {
                title: "No alt".to_owned(),
                published: true,
                fields,
            },
        )
        .await
        .expect_err("alt required");
    assert!(format!("{refused:?}").contains("alt"), "{refused:?}");
    let refused = ctx
        .entity_access
        .create(&bob, name("content"), name("album"), album(&cover, true))
        .await
        .expect_err("someone else's upload");
    assert!(
        format!("{refused:?}").contains("someone else"),
        "{refused:?}"
    );
    let entity = ctx
        .entity_access
        .create(&alice, name("content"), name("album"), album(&cover, true))
        .await
        .expect("saved");
    // The cover field, and the revision the save wrote (thirty-second review Y1).
    let usage = ctx.media.files().references(cover.id).await.expect("usage");
    assert_eq!(usage.len(), 2, "{usage:?}");
    assert!(
        usage
            .iter()
            .any(|row| row.shows() && row.entity_id == entity.id && row.field_name == "cover"),
        "{usage:?}"
    );
    assert!(
        usage
            .iter()
            .any(|row| row.entity_type == corlith_media::REVISION_HOLDER
                && row.entity_id == entity.revision_id),
        "{usage:?}"
    );

    // In use: not deleted. Someone else's file: not theirs to manage.
    let refused = ctx
        .media
        .delete(ctx, &alice, &Actor::principal(&alice), cover.id)
        .await
        .expect_err("in use");
    assert!(matches!(refused, Error::Conflict(_)), "{refused:?}");
    let refused = ctx
        .media
        .delete(ctx, &bob, &Actor::principal(&bob), spare.id)
        .await
        .expect_err("not bob's");
    assert!(matches!(refused, Error::NotFound(_)), "{refused:?}");
    ctx.media
        .delete(ctx, &alice, &Actor::principal(&alice), spare.id)
        .await
        .expect("unused: deleted");
    assert!(matches!(
        ctx.media.files().get(spare.id).await,
        Err(Error::NotFound(_))
    ));
    ctx.entity_access
        .delete(&alice, entity.id)
        .await
        .expect("album deleted");
    assert!(
        ctx.media
            .files()
            .references(cover.id)
            .await
            .expect("usage")
            .is_empty()
    );

    let records = |action: &'static str| async move {
        audit_log(
            ctx,
            &AuditQuery {
                action: Some(action.to_owned()),
                limit: 50,
                ..AuditQuery::default()
            },
        )
        .await
        .expect("audit")
        .entries
    };
    let uploads = records(UPLOAD_ACTION.name()).await;
    let phases: Vec<&str> = uploads
        .iter()
        .filter_map(|entry| entry.summary["phase"].as_str())
        .collect();
    assert_eq!(phases.iter().filter(|p| **p == "attempted").count(), 3);
    assert_eq!(phases.iter().filter(|p| **p == "completed").count(), 2);
    assert_eq!(phases.iter().filter(|p| **p == "failed").count(), 1);
    assert!(uploads.iter().all(|entry| entry.target_kind == "file"));
    assert!(
        uploads
            .iter()
            .any(|entry| entry.summary["file"] == json!(cover.id)
                && entry.summary["sha256"] == json!(cover.sha256))
    );
    let deletes = records(DELETE_ACTION.name()).await;
    assert!(
        deletes
            .iter()
            .any(|entry| entry.target == spare.id.to_string()
                && entry.summary["phase"] == "completed"
                && entry.summary["deleted"] == true)
    );
    assert!(deletes.iter().any(|entry| entry.target == cover.id.to_string()
        && entry.summary["phase"] == "failed"));
}

// -- image renditions through the jobs system ----------------------------------------------------

#[corlith_db::test]
async fn image_renditions_are_generated_by_jobs(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "editor", &[MEDIA_UPLOAD]).await;
    let editor = user(ctx, "editor", &["editor"]).await;
    let editor = principal(ctx, Some(&editor)).await;
    let file = upload_as(
        ctx,
        &editor,
        "big.png",
        None,
        Visibility::Public,
        &png(16, 8),
    )
    .await
    .expect("uploaded");
    let queued = ctx
        .jobs
        .jobs()
        .list(&JobFilter {
            job_type: Some(media::MediaDerive::TYPE.to_owned()),
            ..JobFilter::default()
        })
        .await
        .expect("jobs");
    assert_eq!(queued.len(), 1, "one job per configured rendition");
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("ran");
    let rendition = name("thumb");
    let digest = ctx
        .media
        .media()
        .derivatives
        .rendition("thumb")
        .expect("rendition")
        .digest()
        .expect("digest");
    let derivative = ctx
        .media
        .files()
        .derivative(file.id, &rendition, &digest)
        .await
        .expect("read")
        .expect("generated by the job");
    assert_eq!(derivative.mime, "image/png");
    // Its URL is signed; without the signature nothing is served.
    let view = ctx.media.view(&file);
    // 16 by 8, made 4 wide: the browser is told, to choose among the renditions.
    assert_eq!(view.rendition_sizes["thumb"], (4, 2));
    let url = view.renditions["thumb"].clone();
    let (path, query) = url.split_once('?').expect("signed");
    assert_eq!(path, format!("/files/renditions/thumb/{}", file.id));
    ctx.media
        .serve_rendition(
            "thumb",
            file.id,
            &Method::GET,
            &HeaderMap::new(),
            Some(query),
        )
        .await
        .expect("served");
    assert!(
        ctx.media
            .serve_rendition("thumb", file.id, &Method::GET, &HeaderMap::new(), None)
            .await
            .is_err()
    );
    // Unreferenced files wait out their grace period before collection.
    assert_eq!(
        corlith_kernel::file_uses::collect(ctx)
            .await
            .expect("collected"),
        0
    );
}

/// Pictures from before a rendition was configured are made ready too, each once; private ones and
/// what cannot be scaled hold nothing up.
#[corlith_db::test]
async fn renditions_of_older_pictures_are_made_ready(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "editor", &[MEDIA_UPLOAD]).await;
    let editor = user(ctx, "editor", &["editor"]).await;
    let editor = principal(ctx, Some(&editor)).await;
    let mut files = Vec::new();
    for (name, visibility, wide) in [
        ("one.png", Visibility::Public, 16),
        ("shut.png", Visibility::Private, 17),
        ("two.png", Visibility::Public, 18),
    ] {
        let picture = png(wide, 8);
        let stored = upload_as(ctx, &editor, name, None, visibility, &picture).await;
        files.push(stored.expect("uploaded"));
    }
    let derivatives = &ctx.media.media().derivatives;
    let ready = |index: usize| derivatives.ready("thumb", &files[index]);
    assert!(ready(0).await.expect("read").is_none(), "no job ran yet");
    assert_eq!(ctx.media.prepare().await.expect("prepares"), 2);
    assert!(ready(0).await.expect("read").is_some());
    assert!(ready(1).await.expect("read").is_none(), "a private one");
    assert!(ready(2).await.expect("read").is_some());
    assert_eq!(ctx.media.prepare().await.expect("prepares"), 0, "once");
}

/// Thirtieth review W8: what names a file without using it (the theme's logo, cached with the
/// authority tag) is computed again once the file is collected as garbage, as after a deletion
/// through the gate — not left pointing at a file that is gone.
#[corlith_db::test]
async fn collected_files_invalidate_what_names_them(db: Db) {
    let clock = corlith_cache::ManualClock::fixed();
    let app = AppBuilder::testing(db)
        .clock(clock.clone())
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
    role(ctx, "editor", &[MEDIA_UPLOAD]).await;
    let editor = user(ctx, "editor", &["editor"]).await;
    let editor = principal(ctx, Some(&editor)).await;
    let file = upload_as(
        ctx,
        &editor,
        "logo.png",
        None,
        Visibility::Public,
        &png(4, 4),
    )
    .await
    .expect("uploaded");
    let bin = ctx.cache.bin(Identifier::new("kernel").expect("valid"));
    let computed = std::sync::atomic::AtomicUsize::new(0);
    let read = || async {
        bin.get_or_compute_json("w8-logo", || async {
            computed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let exists = !ctx.media.files().find(&[file.id]).await?.is_empty();
            Ok(corlith_cache::Computed::value(
                exists,
                vec![corlith_kernel::pages::authority_tag()?],
            ))
        })
        .await
        .expect("read")
    };
    assert_eq!(read().await, Some(true));
    assert_eq!(read().await, Some(true));
    clock.advance(std::time::Duration::from_secs(7 * 3600));
    assert_eq!(
        corlith_kernel::file_uses::collect(ctx)
            .await
            .expect("collected"),
        1
    );
    assert_eq!(
        read().await,
        Some(false),
        "a collected file is still named by what was cached before"
    );
    assert_eq!(computed.load(std::sync::atomic::Ordering::SeqCst), 2);
}

// -- settings ----------------------------------------------------------------------------------

#[test]
fn media_settings_are_checked_before_anything_starts() {
    let mut settings = Settings::default();
    assert!(media::plan(&settings).is_ok());
    // The local files directory is `storage.files_dir`, and never inside the served root.
    settings.storage.files_dir = settings.assets.build_dir.join("files");
    let refused = media::plan(&settings).expect_err("served");
    assert!(
        refused.to_string().contains("storage.files_dir"),
        "{refused}"
    );
    settings.storage.files_dir = Settings::default().storage.files_dir;
    let mut with = |value: Value| {
        settings.media = serde_json::from_value(value).expect("section");
        media::plan(&settings)
    };
    assert!(with(json!({ "local_root": "public/build" })).is_err());
    assert!(with(json!({ "temp_dir": "public/build/tmp" })).is_err());
    assert!(
        with(json!({ "public_backend": "s3" })).is_err(),
        "no [media.s3]"
    );
    assert!(with(json!({ "upload": { "allowed_types": ["text/html"] } })).is_err());
    let refused = with(json!({ "upload": { "max_bytes": "hunter2-secret" } })).expect_err("typed");
    assert!(!refused.to_string().contains("hunter2"), "{refused}");
    let refused = with(json!({ "uplaod": {} })).expect_err("unknown key");
    assert!(refused.to_string().contains("media"), "{refused}");
    assert!(with(json!({ "renditions": [{ "name": "x", "operations": [] }] })).is_err());
    // Thirty-second review Y2: the grace period has a lower bound.
    for secs in [0, corlith_media::MIN_GC_GRACE_SECS - 1] {
        let refused = with(json!({ "gc_grace_secs": secs })).expect_err("too short");
        assert!(refused.to_string().contains("gc_grace_secs"), "{refused}");
    }
    assert!(with(json!({ "gc_grace_secs": corlith_media::MIN_GC_GRACE_SECS })).is_ok());
}

#[corlith_db::test]
async fn the_object_store_backend_holds_files_too(db: Db) {
    let endpoint =
        std::env::var("TEST_S3_ENDPOINT").unwrap_or_else(|_| "http://127.0.0.1:39009".to_owned());
    let app = AppBuilder::testing(db)
        .settings(|settings| {
            media_settings(settings);
            settings.media = serde_json::from_value(json!({
                "public_backend": "s3",
                "private_backend": "local",
                "s3": {
                    "endpoint": endpoint,
                    "region": "us-east-1",
                    "bucket": "corlith",
                    "access_key_id": "corlith",
                    "secret_access_key": "corlith-secret",
                    "allow_http": true,
                    "prefix": format!("kernel-{}/", uuid::Uuid::now_v7().simple()),
                },
            }))
            .expect("section");
        })
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    role(ctx, "editor", &[MEDIA_UPLOAD]).await;
    let editor = user(ctx, "editor", &["editor"]).await;
    let editor = principal(ctx, Some(&editor)).await;
    let public = upload_as(ctx, &editor, "a.png", None, Visibility::Public, &png(3, 3))
        .await
        .expect("stored in the object store");
    assert_eq!(public.backend, "s3");
    let private = upload_as(ctx, &editor, "b.png", None, Visibility::Private, &png(3, 3))
        .await
        .expect("stored locally");
    assert_eq!(private.backend, "local");
    assert_eq!(stored_bytes(ctx, &public).await[..8], *b"\x89PNG\r\n\x1a\n");
    ctx.media
        .delete(ctx, &editor, &Actor::principal(&editor), public.id)
        .await
        .expect("deleted from the object store");
}

// -- formatted text ----------------------------------------------------------------------------

#[corlith_db::test]
async fn rich_text_shows_same_site_media_images(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let id = uuid::Uuid::now_v7();
    let html = ctx
        .text
        .render(&FormattedText {
            value: format!(
                "<p><img src=\"/files/{id}\" alt=\"A photo\"><img src=\"https://elsewhere.example/x.png\" alt=\"x\"></p>"
            ),
            format: name("rich"),
        })
        .await;
    let html = serde_json::to_value(html).expect("json")["safe_html"]
        .as_str()
        .expect("markup")
        .to_owned();
    assert!(html.contains(&format!("src=\"/files/{id}\"")), "{html}");
    assert!(
        !html.contains("elsewhere.example"),
        "other hosts stay refused: {html}"
    );
}

#[corlith_db::test]
async fn the_module_registers_fields_jobs_and_reserves_its_name(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    for field_type in ["file", "image"] {
        assert_eq!(
            ctx.field_types.provider_of(field_type).as_deref(),
            Some(media::MEDIA_MODULE)
        );
    }
    assert!(corlith_kernel::is_reserved(media::MEDIA_MODULE));
    assert!(!corlith_kernel::TRUSTED_READ_PROVIDERS.contains(&media::MEDIA_MODULE));
    // Media decides nothing about reading entities: no read hook, so it never keeps a page
    // out of the cache by itself, and never serves one stale either.
    for hook in ["entity.load", "entity.access", "entity.restrict_query"] {
        assert!(
            !ctx.hooks
                .providers(hook)
                .iter()
                .any(|p| p == media::MEDIA_MODULE),
            "{hook}"
        );
    }
    let bus: Arc<HookBus> = Arc::clone(&ctx.hooks);
    assert!(
        bus.providers("entity.validate")
            .iter()
            .any(|p| p == media::MEDIA_MODULE)
    );
}

/// A new site makes two smaller copies of a picture, never larger than the picture, also after it
/// was started again; what its settings say comes first.
#[corlith_db::test]
async fn a_new_site_has_two_renditions(db: Db) {
    let names = |app: &App| -> Vec<String> {
        let renditions = &app.context().media.settings().renditions;
        renditions.iter().map(|one| one.name.to_string()).collect()
    };
    for _ in 0..2 {
        let app = AppBuilder::testing(db.clone())
            .build()
            .await
            .expect("builds");
        assert_eq!(names(&app), ["medium", "large"]);
        // What an older site is told to write into its settings makes the same ones.
        let dir = tempfile::tempdir().expect("dir");
        let file = dir.path().join("corlith.toml");
        std::fs::write(&file, media::STARTING_RENDITIONS).expect("written");
        let told = Settings::load_from(&file).expect("settings");
        let told = media::plan(&told).expect("media settings").renditions;
        let made = &app.context().media.settings().renditions;
        for (made, told) in made.iter().zip(&told) {
            assert_eq!(
                (&made.name, made.digest().ok()),
                (&told.name, told.digest().ok())
            );
        }
        assert_eq!(made.len(), told.len());
    }
    assert_eq!(names(&app(db.clone()).await), ["thumb"]);
    let none = AppBuilder::testing(db)
        .settings(|settings| {
            settings.media = serde_json::from_value(json!({ "renditions": [] })).expect("settings");
        })
        .build()
        .await
        .expect("builds");
    assert!(names(&none).is_empty());
}

/// A new site takes films and sound, also after it was started again; what its settings say comes
/// first, and a site that was there before keeps its types and is told the setting.
#[corlith_db::test]
async fn a_new_site_takes_films_and_sound(db: Db) {
    let film = [&[0, 0, 0, 24][..], b"ftypisom\0\0\x02\0isomiso2", &[7; 64]].concat();
    let sound = [&[0, 0, 0, 24][..], b"ftypM4A \0\0\x02\0isomiso2", &[7; 64]].concat();
    for _ in 0..2 {
        let app = AppBuilder::testing(db.clone())
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        let types = &ctx.media.policy().allowed_types;
        assert!(
            media::STARTING_FILMS
                .iter()
                .all(|film| types.iter().any(|one| one == film))
        );
    }
    let app = AppBuilder::testing(db.clone())
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    role(ctx, "editor", &[MEDIA_UPLOAD]).await;
    let editor = user(ctx, "editor", &["editor"]).await;
    let editor = principal(ctx, Some(&editor)).await;
    let upload = async |ctx: &AppContext, name: &str, bytes: &[u8]| {
        upload_as(ctx, &editor, name, None, Visibility::Public, bytes).await
    };
    // What is shown and said is what gets through: the smaller of the setting and a request.
    let most = ctx.media.policy().max_bytes;
    assert!(most < UploadPolicy::default().max_bytes && most < ctx.body_limit as u64);
    let mut long = film.clone();
    long.resize(usize::try_from(most).expect("small") + 1, 7);
    let refused = upload(ctx, "long.mp4", &long).await.expect_err("too large");
    assert!(refused.to_string().contains("at most 7.9 MB"), "{refused}");
    let kept = upload(ctx, "oven.mp4", &film).await.expect("a film");
    assert_eq!(kept.mime, "video/mp4");
    let kept = upload(ctx, "bell.m4a", &sound).await.expect("a sound");
    assert_eq!(kept.mime, "audio/mp4");
    // The bytes decide, as for every file.
    for (name, bytes) in [
        ("bell.mp4", &sound[..]),
        ("oven.webm", &film[..]),
        ("page.mp4", b"<html><script>alert(1)</script></html>"),
    ] {
        upload(ctx, name, bytes).await.expect_err(name);
    }

    let said = AppBuilder::testing(db.clone())
        .settings(|settings| {
            let only = json!({ "upload": { "allowed_types": ["image/png"] } });
            settings.media = serde_json::from_value(only).expect("settings");
        })
        .build()
        .await
        .expect("builds");
    assert_eq!(said.context().media.policy().allowed_types, ["image/png"]);

    // A site made before.
    app.context()
        .config
        .delete("system.module.films")
        .await
        .expect("forgotten");
    let older = AppBuilder::testing(db).build().await.expect("builds");
    let ctx = older.context();
    let types = UploadPolicy::default().allowed_types;
    assert_eq!(ctx.media.policy().allowed_types, types);
    let refused = upload(ctx, "loaf.mp4", &[&film[..], b"other"].concat()).await;
    let refused = refused.expect_err("not allowed").to_string();
    assert!(refused.contains("media.upload.allowed_types"), "{refused}");
}

/// Pictures uploaded before a rendition was set up get theirs when somebody first looks.
#[corlith_db::test]
async fn older_pictures_get_a_new_rendition_when_it_is_asked_for(db: Db) {
    let app = AppBuilder::testing(db)
        .settings(media_settings)
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    role(ctx, "editor", &[MEDIA_UPLOAD]).await;
    let editor = user(ctx, "editor", &["editor"]).await;
    let editor = principal(ctx, Some(&editor)).await;
    let picture = png(16, 8);
    let file = upload_as(ctx, &editor, "old.png", None, Visibility::Public, &picture).await;
    let file = file.expect("uploaded");
    // No job has made it, as none does for a picture that was there before.
    let thumb = ctx
        .media
        .media()
        .derivatives
        .rendition("thumb")
        .expect("one")
        .clone();
    let digest = thumb.digest().expect("digest");
    let made = async || {
        let found = ctx
            .media
            .files()
            .derivative(file.id, &thumb.name, &digest)
            .await;
        found.expect("read").is_some()
    };
    assert!(!made().await);
    let url = ctx.media.view(&file).renditions["thumb"].clone();
    let (_, signed) = url.split_once('?').expect("signed");
    let headers = HeaderMap::new();
    let served = ctx
        .media
        .serve_rendition("thumb", file.id, &Method::GET, &headers, Some(signed))
        .await;
    assert_eq!(
        served.expect("served").expect("no card shows it").status(),
        200
    );
    assert!(made().await);
}
