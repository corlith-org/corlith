//! Files and media through the whole HTTP stack, on every backend: the library and upload
//! routes need a trusted role (a self-registered account cannot upload), CSRF, the upload
//! slots keyed on the client address the kernel resolved (never a raw header), the crate's
//! serving headers surviving the stack, the cache rules for pages and files that touch
//! private media (eighth review precondition), deletion and the content form's props.

mod common;

use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::settings::Registration;
use corlith_core::{HookBus, handler_fn};
use corlith_db::Db;
use corlith_entity::{FieldDefinition, Subtype};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::Actor;
use corlith_kernel::media::{MEDIA_ADMINISTER, MEDIA_PURGE, MEDIA_UPLOAD};
use corlith_kernel::{App, AppContext};
use corlith_mail::testing::MemoryTransport;
use corlith_media::ClientKey;
use serde_json::{Value, json};

const BOUNDARY: &str = "corlith-media-boundary";
const NEW_PASSWORD: &str = "a brand new passphrase 42";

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

/// A 2 × 2 grey RGB PNG, built by hand.
fn png() -> Vec<u8> {
    png_of(128)
}

/// A 2 × 2 RGB PNG of one grey `shade` (different shades: different files, never reused as
/// duplicates).
fn png_of(shade: u8) -> Vec<u8> {
    use std::io::Write;
    let chunk = |out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&u32::try_from(data.len()).expect("small").to_be_bytes());
        let mut typed = kind.to_vec();
        typed.extend_from_slice(data);
        out.extend_from_slice(&typed);
        out.extend_from_slice(&crc32(&typed).to_be_bytes());
    };
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let row = [0, shade, shade, shade, shade, shade, shade];
    zlib.write_all(&[row, row].concat()).expect("compressed");
    let idat = zlib.finish().expect("compressed");
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 2, 8, 2, 0, 0, 0]);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn multipart(
    filename: &str,
    content_type: &str,
    bytes: &[u8],
    visibility: Option<&str>,
) -> Vec<u8> {
    let mut body = Vec::new();
    if let Some(visibility) = visibility {
        body.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"visibility\"\r\n\r\n{visibility}\r\n"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n\
             Content-Type: {content_type}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    body
}

fn upload_request(
    body: Vec<u8>,
    peer: Option<&str>,
    forwarded: Option<&str>,
) -> axum::http::Request<Body> {
    let mut builder = corlith_http::testing::request(Method::POST, "/admin/media")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header("accept", "application/json");
    if let Some(forwarded) = forwarded {
        builder = builder.header("x-forwarded-for", forwarded);
    }
    let mut request = builder.body(Body::from(body)).expect("request");
    if let Some(peer) = peer {
        let peer: SocketAddr = format!("{peer}:4000").parse().expect("address");
        request.extensions_mut().insert(ConnectInfo(peer));
    }
    request
}

async fn upload(
    client: &mut TestClient,
    filename: &str,
    bytes: &[u8],
    visibility: Option<&str>,
) -> TestResponse {
    client
        .send(upload_request(
            multipart(filename, "application/octet-stream", bytes, visibility),
            None,
            None,
        ))
        .await
}

/// A user holding a role (made with the first one) that may upload and write `album`
/// content, signed in.
async fn editor(app: &App, username: &str) -> TestClient {
    let ctx = app.context();
    let roles = ctx.roles.list().await.expect("roles");
    if !roles.iter().any(|role| role.name == "media_editor") {
        if ctx
            .subtypes
            .get(&name("content"), &name("album"))
            .await
            .is_err()
        {
            albums(ctx).await;
        }
        role(
            ctx,
            "media_editor",
            &[
                "admin.access",
                MEDIA_UPLOAD,
                "content.album.create",
                "content.album.edit_own",
                "content.album.delete_own",
            ],
        )
        .await;
    }
    user(ctx, username, &["media_editor"]).await;
    login(app, username).await
}

async fn albums(ctx: &AppContext) {
    let subtype = Subtype::new(name("content"), name("album"), "Album")
        .with_field(FieldDefinition::new(name("cover"), "Cover", name("image")));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("subtype");
}

fn file_id(response: &TestResponse) -> String {
    assert_eq!(response.status, StatusCode::CREATED, "{}", response.text());
    response.json()["file"]["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

// -- who may upload ----------------------------------------------------------------------------

/// An account made through the public sign-up form and its mailed link: what anyone can get
/// while sign-up is open.
async fn self_registered(app: &App, sent: &MemoryTransport) -> TestClient {
    let ctx = app.context();
    let mut client = visitor(app).await;
    let response = client
        .inertia_json(
            Method::POST,
            "/register",
            &json!({ "email": "stranger@example.com" }),
        )
        .await;
    assert_eq!(response.status, StatusCode::FOUND);
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("delivered");
    let mail = sent.sent().pop().expect("a link");
    let text = mail.text.as_deref().expect("text");
    let start = text.find("/verify?token=").expect("link") + "/verify?token=".len();
    let token = text[start..].split_whitespace().next().expect("token");
    let response = client
        .inertia_json(
            Method::POST,
            "/verify",
            &json!({
                "token": token,
                "username": "stranger",
                "password": NEW_PASSWORD,
                "password_confirmation": NEW_PASSWORD,
            }),
        )
        .await;
    assert_eq!(response.status, StatusCode::FOUND, "{}", response.text());
    let response = client
        .inertia_json(
            Method::POST,
            "/login",
            &json!({ "identifier": "stranger", "password": NEW_PASSWORD }),
        )
        .await;
    assert_eq!(response.status, StatusCode::FOUND, "signed in");
    client
}

#[corlith_db::test]
async fn a_self_registered_account_cannot_upload(db: Db) {
    let transport = MemoryTransport::new();
    let sent = transport.clone();
    let app = app_with(db, |builder| {
        builder
            .mail_transport(std::sync::Arc::new(transport))
            .settings(|settings| settings.accounts.registration = Registration::Open)
    })
    .await;
    let ctx = app.context();
    let mut stranger = self_registered(&app, &sent).await;
    // The library and the upload route are refused before anything is read.
    let library = stranger.inertia_get("/admin/media").await;
    assert_eq!(library.status, StatusCode::FORBIDDEN);
    let response = upload(&mut stranger, "a.png", &png(), None).await;
    assert_eq!(
        response.status,
        StatusCode::FORBIDDEN,
        "{}",
        response.text()
    );
    // Even an administrator cannot open uploading to every signed-in user.
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let response = send(
        &mut root,
        Method::PUT,
        "/admin/people/permissions",
        json!({
            "grants": { "authenticated": ["content.view_published", MEDIA_UPLOAD] },
            "confirm_restricted": true,
        }),
        "/admin/people/permissions",
    )
    .await;
    let errors = errors_after(&mut root, &response, "/admin/people/permissions").await;
    assert!(
        errors["grants.authenticated"]
            .as_str()
            .is_some_and(|message| message.contains("never to every signed-in user")),
        "{errors}"
    );
    let response = upload(&mut stranger, "a.png", &png(), None).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    assert_eq!(
        ctx.media
            .files()
            .list(None, 0, 10)
            .await
            .expect("list")
            .total,
        0
    );

    // The permissions page says why.
    let permissions = page(
        &mut root,
        "/admin/people/permissions",
        "Admin/People/Permissions",
    )
    .await;
    let upload_permission = permissions.props["permissions"]
        .as_array()
        .expect("list")
        .iter()
        .find(|p| p["id"] == MEDIA_UPLOAD)
        .expect("declared")
        .clone();
    assert_eq!(upload_permission["restricted"], true);
    for role in ["anonymous", "authenticated"] {
        assert!(upload_permission["unavailable"][role].is_string(), "{role}");
    }
}

#[corlith_db::test]
async fn uploading_needs_the_permission_and_the_csrf_token(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    // Anonymous: sent to log in (or refused), never stored.
    let mut anonymous = visitor(&app).await;
    let response = upload(&mut anonymous, "a.png", &png(), None).await;
    assert!(
        matches!(response.status.as_u16(), 302 | 303 | 401 | 403),
        "{}",
        response.status
    );
    // An account with only the admin area.
    role(ctx, "viewer", &["admin.access"]).await;
    user(ctx, "viewer", &["viewer"]).await;
    let mut viewer = login(&app, "viewer").await;
    assert_eq!(
        viewer.inertia_get("/admin/media").await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        upload(&mut viewer, "a.png", &png(), None).await.status,
        StatusCode::FORBIDDEN
    );
    // An editor without the CSRF header: refused.
    let mut ed = editor(&app, "editor1").await;
    let response = ed
        .send_without_xsrf(upload_request(
            multipart("a.png", "image/png", &png(), None),
            None,
            None,
        ))
        .await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    assert_eq!(
        ctx.media
            .files()
            .list(None, 0, 10)
            .await
            .expect("list")
            .total,
        0
    );
    // With it: stored, and listed.
    let id = file_id(&upload(&mut ed, "a.png", &png(), None).await);
    let library = page(&mut ed, "/admin/media", "Admin/Media/Index").await;
    assert_props(
        &library,
        &[
            "films",
            "files",
            "upload",
            "all_files",
            "suggested_renditions",
        ],
    );
    assert_eq!(library.props["files"]["items"][0]["id"], json!(id));
    assert_eq!(library.props["upload"]["allowed"], true);
    assert_eq!(library.props["all_files"], false);
    assert_eq!(library.props["films"], Value::Null, "not theirs to allow");
    let show = page(&mut ed, &format!("/admin/media/{id}"), "Admin/Media/Show").await;
    assert_props(
        &show,
        &[
            "file",
            "owner",
            "status",
            "sha256",
            "usage",
            "usage_more",
            "can_delete",
            "can_purge",
            "cache_minutes",
            "same_content",
        ],
    );
    assert_eq!(show.props["owner"], "editor1");
    assert_eq!(show.props["cache_minutes"], 5);
    assert_eq!(
        show.props["same_content"],
        json!([]),
        "listed to holders of media.purge only"
    );
    // A refused file is a 422 on `file`.
    let response = upload(&mut ed, "a.jpg", &png(), None).await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        response.json()["error"]["fields"]["file"].is_array(),
        "{}",
        response.text()
    );
    // Another editor sees only their own files; an administrator sees every file.
    let mut other = editor(&app, "other").await;
    let library = page(&mut other, "/admin/media", "Admin/Media/Index").await;
    assert_eq!(library.props["files"]["total"], 0);
    assert_eq!(
        other
            .inertia_get(&format!("/admin/media/{id}"))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    role(ctx, "librarian", &["admin.access", MEDIA_ADMINISTER]).await;
    user(ctx, "librarian", &["librarian"]).await;
    let mut librarian = login(&app, "librarian").await;
    let library = page(&mut librarian, "/admin/media", "Admin/Media/Index").await;
    assert_eq!(library.props["all_files"], true);
    assert_eq!(library.props["files"]["total"], 1);
    assert_eq!(library.props["upload"]["allowed"], false);
    // The menu leads there whichever of the two permissions opens the page.
    assert!(
        library.props["menu"]
            .to_string()
            .contains("\"/admin/media\"")
    );
}

#[corlith_db::test]
async fn y5_upload_slots_are_keyed_on_the_resolved_client(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|settings| settings.http.trusted_proxies = vec!["10.0.0.0/16".to_owned()])
    })
    .await;
    let ctx = app.context();
    albums(ctx).await;
    let mut editor = editor(&app, "editor1").await;
    let per_client = ctx.media.slots().limits().per_client;
    let held: Vec<_> = (0..per_client)
        .map(|n| {
            ctx.media
                .slots()
                .acquire(
                    uuid::Uuid::from_u128(500 + n as u128),
                    ClientKey::from_ip("203.0.113.7".parse().expect("ip")),
                    false,
                )
                .expect("slot")
        })
        .collect();
    let body = || multipart("a.png", "image/png", &png(), None);
    // Behind the trusted proxy the client is the forwarded address: busy.
    let response = editor
        .send(upload_request(
            body(),
            Some("10.0.0.9"),
            Some("203.0.113.7"),
        ))
        .await;
    assert_eq!(response.status, StatusCode::CONFLICT, "{}", response.text());
    // A peer that is not a trusted proxy is the client, whatever it claims: not busy …
    let response = editor
        .send(upload_request(
            body(),
            Some("198.51.100.1"),
            Some("203.0.113.7"),
        ))
        .await;
    assert_eq!(response.status, StatusCode::CREATED, "{}", response.text());
    // … and claiming another address does not let the held client through.
    let response = editor
        .send(upload_request(
            body(),
            Some("203.0.113.7"),
            Some("192.0.2.1"),
        ))
        .await;
    assert_eq!(response.status, StatusCode::CONFLICT);
    drop(held);
    let response = editor
        .send(upload_request(body(), Some("203.0.113.7"), None))
        .await;
    assert_eq!(response.status, StatusCode::CREATED);
}

// -- serving through the stack ----------------------------------------------------------------

fn header<'a>(response: &'a TestResponse, name: &str) -> &'a str {
    response.header(name).unwrap_or_default()
}

#[corlith_db::test]
async fn files_keep_the_crate_headers_through_the_whole_stack(db: Db) {
    let app = app(db).await;
    let mut editor = editor(&app, "editor1").await;
    let public = file_id(&upload(&mut editor, "a.png", &png(), None).await);
    let private = file_id(&upload(&mut editor, "b.png", &png_of(61), Some("private")).await);

    // A returning visitor (who already holds its cookies) may be served from shared caches.
    let mut visitor = visitor(&app).await;
    let response = visitor.get(&format!("/files/{public}")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(header(&response, "content-type"), "image/png");
    assert_eq!(header(&response, "x-content-type-options"), "nosniff");
    assert_eq!(
        header(&response, "content-security-policy"),
        corlith_media::serve::FILE_CSP
    );
    assert!(header(&response, "content-disposition").starts_with("inline"));
    assert!(header(&response, "cache-control").starts_with("public, max-age="));
    assert_eq!(&response.body[..8], b"\x89PNG\r\n\x1a\n");
    // A first-time visitor is given no cookie, so the answer keeps the file's own policy.
    let mut fresh = TestClient::new(app.router());
    let response = fresh.get(&format!("/files/{public}")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert!(response.header_all("set-cookie").is_empty());
    assert!(header(&response, "cache-control").starts_with("public, max-age="));
    // An answer that carries a cookie (here the removal of a dead session's) is never stored
    // by a shared cache.
    fresh.set_cookie("corlith_session", "AAAAAAAAAAAAAAAAAAAAAA");
    let response = fresh.get(&format!("/files/{public}")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert!(!response.header_all("set-cookie").is_empty());
    assert_eq!(header(&response, "cache-control"), "no-store");

    // A private file: hidden from visitors (the 404 of a missing file), and never stored by
    // any cache when its owner fetches it.
    let response = visitor.get(&format!("/files/{private}")).await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
    assert!(!header(&response, "cache-control").contains("public"));
    let missing = visitor
        .get(&format!("/files/{}", uuid::Uuid::now_v7()))
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let response = editor.get(&format!("/files/{private}")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(header(&response, "cache-control"), "private, no-store");
    assert_eq!(header(&response, "x-content-type-options"), "nosniff");
    assert_eq!(
        header(&response, "content-security-policy"),
        corlith_media::serve::FILE_CSP
    );
    // Other methods are not served.
    let response = editor
        .send(
            corlith_http::testing::request(Method::DELETE, &format!("/files/{public}"))
                .body(Body::empty())
                .expect("request"),
        )
        .await;
    assert_eq!(response.status, StatusCode::METHOD_NOT_ALLOWED);
}

// -- the page cache ------------------------------------------------------------------------------

async fn album_with(client: &mut TestClient, file: &str) -> String {
    let response = send(
        client,
        Method::POST,
        "/admin/content/content/new/album",
        json!({
            "title": "Holiday",
            "published": true,
            "fields": { "cover": { "file_id": file, "alt": "A grey square" } },
        }),
        "/admin/content/content/new/album",
    )
    .await;
    assert_eq!(response.status, StatusCode::FOUND, "{}", response.text());
    let list = client.inertia_get("/admin/content/content").await;
    list.page().props["items"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["title"] == "Holiday")
        .and_then(|item| item["id"].as_str())
        .expect("created")
        .to_owned()
}

#[corlith_db::test]
async fn pages_touching_private_media_are_never_cached(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    albums(ctx).await;
    let mut editor = editor(&app, "editor1").await;
    let private = file_id(&upload(&mut editor, "b.png", &png_of(61), Some("private")).await);
    let entity = album_with(&mut editor, &private).await;
    let path = format!("/content/{entity}");

    let before = ctx.pages.stats();
    for visit in 0..2 {
        let mut visitor = visitor(&app).await;
        let response = visitor.inertia_get(&path).await;
        assert_eq!(response.status, StatusCode::OK, "visit {visit}");
        assert_eq!(header(&response, "cache-control"), "no-store");
        let page = response.page();
        assert_eq!(page.props["media"][&private]["visibility"], "private");
        // The private file itself is served to this visitor, who may view the album, as
        // `private, no-store`.
        let file = visitor.get(&format!("/files/{private}")).await;
        assert_eq!(file.status, StatusCode::OK);
        assert_eq!(header(&file, "cache-control"), "private, no-store");
    }
    let after = ctx.pages.stats();
    assert_eq!(after.hits, before.hits, "never served from the cache");

    // The same page with a public image is cached: the second visitor gets the stored page.
    let public = file_id(&upload(&mut editor, "a.png", &png(), None).await);
    let entity = album_with(&mut editor, &public).await;
    let path = format!("/content/{entity}");
    let before = ctx.pages.stats();
    for _ in 0..2 {
        let mut visitor = visitor(&app).await;
        let response = visitor.inertia_get(&path).await;
        assert_eq!(
            response.page().props["media"][&public]["visibility"],
            "public"
        );
    }
    assert_eq!(
        ctx.pages.stats().hits,
        before.hits + 1,
        "the second visit is a hit"
    );

    // Changing the image is never served stale.
    let replacement = file_id(&upload(&mut editor, "c.png", &png_of(62), None).await);
    let edit = editor
        .inertia_get(&format!("/admin/content/content/{entity}/edit"))
        .await
        .page();
    assert!(
        edit.props["media"][&public].is_object(),
        "the form knows the file"
    );
    assert_eq!(edit.props["upload"]["allowed"], true);
    let revision = edit.props["entity"]["revision_id"].clone();
    let response = send(
        &mut editor,
        Method::PUT,
        &format!("/admin/content/content/{entity}"),
        json!({
            "title": "Holiday",
            "published": true,
            "revision_id": revision,
            "fields": { "cover": { "file_id": replacement, "alt": "Another" } },
        }),
        &format!("/admin/content/content/{entity}/edit"),
    )
    .await;
    assert_eq!(
        response.status,
        StatusCode::SEE_OTHER,
        "{}",
        response.text()
    );
    let mut fresh = visitor(&app).await;
    let page = fresh.inertia_get(&path).await.page();
    assert!(
        page.props["media"][&replacement].is_object(),
        "fresh: {}",
        page.props["media"]
    );
    assert!(page.props["media"][&public].is_null());

    // A module deciding access to media through an entity read hook keeps every page out of
    // the cache (it could not be invalidated by the data alone).
    ctx.hooks.register(
        "entity.content.access",
        corlith_kernel::media::MEDIA_MODULE,
        HookBus::DEFAULT_PRIORITY,
        handler_fn(|payload: Value| async move { Ok(payload) }),
    );
    let anonymous = ctx.access.principal_for(None).await.expect("principal");
    let reason = ctx.pages.bypass_reason(&anonymous).expect("bypassed");
    assert!(reason.contains("media"), "{reason}");
    let before = ctx.pages.stats();
    for _ in 0..2 {
        let mut visitor = visitor(&app).await;
        assert_eq!(visitor.inertia_get(&path).await.status, StatusCode::OK);
    }
    let after = ctx.pages.stats();
    assert_eq!(after.hits, before.hits);
    assert_eq!(after.bypassed, before.bypassed + 2);
}

// -- deletion ------------------------------------------------------------------------------------

#[corlith_db::test]
async fn files_are_deleted_only_when_unused(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    albums(ctx).await;
    let mut editor = editor(&app, "editor1").await;
    let used = file_id(&upload(&mut editor, "a.png", &png(), None).await);
    let unused = file_id(&upload(&mut editor, "b.png", &png_of(60), None).await);
    album_with(&mut editor, &used).await;

    let response = send(
        &mut editor,
        Method::DELETE,
        &format!("/admin/media/{used}"),
        json!({}),
        &format!("/admin/media/{used}"),
    )
    .await;
    assert_redirect(&response, 303, &format!("/admin/media/{used}"));
    let flash = flash_after(&mut editor, &response).await;
    assert!(flash.iter().any(|m| m.contains("in use")), "{flash:?}");
    let show = page(
        &mut editor,
        &format!("/admin/media/{used}"),
        "Admin/Media/Show",
    )
    .await;
    assert_eq!(show.props["can_delete"], false);
    // The field by its label (thirty-second review Y9), with the item it is in.
    let field = show.props["usage"]
        .as_array()
        .expect("usage")
        .iter()
        .find(|place| place["kind"] == "field")
        .expect("the field that shows it");
    assert_eq!(field["field"], "Cover");
    assert_eq!(field["live"], true);
    assert_eq!(field["entity"]["title"], "Holiday");

    // Without the CSRF header nothing happens.
    let response = editor
        .send_without_xsrf(
            corlith_http::testing::inertia(
                Method::DELETE,
                &format!("/admin/media/{unused}"),
                editor.version(),
            )
            .body(Body::empty())
            .expect("request"),
        )
        .await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    let response = send(
        &mut editor,
        Method::DELETE,
        &format!("/admin/media/{unused}"),
        json!({}),
        "/admin/media",
    )
    .await;
    assert_redirect(&response, 303, "/admin/media");
    assert!(
        ctx.media
            .files()
            .get(unused.parse().expect("uuid"))
            .await
            .is_err()
    );
}

// -- erasing (thirty-second review Y1) and what the usage list tells (Y9) ------------------------

/// Y1: an administrator erases a file content uses, from the library: only after confirming
/// who they are (the step-up dialog's error, then the password), and someone without
/// `media.purge` cannot at all — refused before any password is asked (thirty-third review Z9:
/// the uploader here has confirmed who they are, as `login` does, so before the reordering too
/// the refusal was the permission's 403; one who has not is refused the same way). The file
/// and the item's page go on without it, and the page a visitor was served from the cache
/// before shows it no more (the purge's own cache invalidation, M14).
#[corlith_db::test]
async fn y1_a_file_in_use_is_erased_from_the_library_after_a_step_up(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    albums(ctx).await;
    let mut editor = editor(&app, "editor1").await;
    let used = file_id(&upload(&mut editor, "a.png", &png(), None).await);
    let album = album_with(&mut editor, &used).await;
    let purge = format!("/admin/media/{used}/purge");
    let show = format!("/admin/media/{used}");
    // A visitor's page of the item, twice: the second from the cache.
    let item = format!("/content/{album}");
    let mut visitor = visitor(&app).await;
    for _ in 0..2 {
        let shown = page(&mut visitor, &item, "Site/Entity").await;
        assert!(
            shown.props["media"].get(&used).is_some(),
            "{}",
            shown.props["media"]
        );
    }
    // An uploader may not erase, even their own file.
    let page_props = page(&mut editor, &show, "Admin/Media/Show").await;
    assert_eq!(page_props.props["can_purge"], false);
    let refused = send(&mut editor, Method::POST, &purge, json!({}), &show).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text());
    let mut unconfirmed = sign_in(&app, "editor1").await;
    let refused = send(&mut unconfirmed, Method::POST, &purge, json!({}), &show).await;
    assert_eq!(
        refused.status,
        StatusCode::FORBIDDEN,
        "asked for a password before being refused: {}",
        refused.text()
    );
    // An administrator who has not confirmed who they are is asked to.
    let mut root = sign_in(&app, "root").await;
    let page_props = page(&mut root, &show, "Admin/Media/Show").await;
    assert_eq!(page_props.props["can_purge"], true);
    assert_eq!(page_props.props["can_delete"], false);
    let asked = send(&mut root, Method::POST, &purge, json!({}), &show).await;
    assert!(asked.status.is_redirection(), "{}", asked.text());
    assert_eq!(asked.location(), Some(show.as_str()));
    let errors = root.inertia_get(&show).await.page().props["errors"].clone();
    assert!(errors.get("step_up").is_some(), "{errors}");
    assert!(
        ctx.media
            .files()
            .get(used.parse().expect("uuid"))
            .await
            .is_ok(),
        "erased without the step-up"
    );
    let confirmed = step_up(&mut root).await;
    assert_eq!(confirmed.status, StatusCode::FOUND);
    // Without the CSRF header nothing happens, stepped up or not.
    let forged = root
        .send_without_xsrf(
            corlith_http::testing::inertia(Method::POST, &purge, root.version())
                .body(Body::empty())
                .expect("request"),
        )
        .await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    assert!(
        ctx.media
            .files()
            .get(used.parse().expect("uuid"))
            .await
            .is_ok(),
        "erased by a request without the CSRF header"
    );
    let erased = send(&mut root, Method::POST, &purge, json!({}), &show).await;
    assert!(erased.status.is_redirection(), "{}", erased.text());
    assert_eq!(erased.location(), Some("/admin/media"));
    let flash = flash_after(&mut root, &erased).await;
    assert!(
        flash
            .iter()
            .any(|m| m.contains("Erased a.png: its stored copies are gone")
                && m.contains(
                    "A last pass in 2 hours removes anything a write still running leaves"
                )
                && m.contains("up to 5 minutes more")),
        "{flash:?}"
    );
    assert!(
        ctx.media
            .files()
            .get(used.parse().expect("uuid"))
            .await
            .is_err(),
        "the file is still stored"
    );
    assert_eq!(
        visitor.get(&format!("/files/{used}")).await.status,
        StatusCode::NOT_FOUND
    );
    let shown = page(&mut visitor, &item, "Site/Entity").await;
    assert!(
        shown.props["media"].get(&used).is_none(),
        "the cached page still shows the erased file: {}",
        shown.props["media"]
    );
}

/// Thirty-third review Z9: erasing is reached through the media library, whose gate is
/// `media.upload` or `media.administer`; `media.purge` alone opens nothing (decided and
/// documented: a role that erases files also holds `media.administer`, which shows every file
/// and what names it). With both, the library and the erasing page are reached.
#[corlith_db::test]
async fn z9_erasing_needs_the_library_as_well(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    albums(ctx).await;
    let mut uploader = editor(&app, "editor1").await;
    let file = file_id(&upload(&mut uploader, "a.png", &png(), None).await);
    role(ctx, "eraser", &["admin.access", MEDIA_PURGE]).await;
    user(ctx, "eraser", &["eraser"]).await;
    let mut eraser = login(&app, "eraser").await;
    assert_eq!(
        eraser.inertia_get("/admin/media").await.status,
        StatusCode::FORBIDDEN
    );
    let dashboard = page(&mut eraser, "/admin", "Admin/Dashboard").await;
    assert!(
        !dashboard.props["menu"]
            .to_string()
            .contains("\"/admin/media\""),
        "no entry for a page that does not open"
    );
    assert_eq!(
        eraser
            .inertia_get(&format!("/admin/media/{file}"))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    role(
        ctx,
        "librarian",
        &["admin.access", MEDIA_PURGE, MEDIA_ADMINISTER],
    )
    .await;
    user(ctx, "librarian", &["librarian"]).await;
    let mut librarian = login(&app, "librarian").await;
    page(&mut librarian, "/admin/media", "Admin/Media/Index").await;
    let shown = page(
        &mut librarian,
        &format!("/admin/media/{file}"),
        "Admin/Media/Show",
    )
    .await;
    assert_eq!(shown.props["can_purge"], true);
    assert_eq!(shown.props["same_content"], json!([]));
    // Z7: the same bytes uploaded by another account are another file, which an erasure of this
    // one leaves: the erasing page lists it, to be erased from its own page.
    let mut other = editor(&app, "editor2").await;
    let copy = file_id(&upload(&mut other, "copy.png", &png(), None).await);
    assert_ne!(copy, file);
    let shown = page(
        &mut librarian,
        &format!("/admin/media/{file}"),
        "Admin/Media/Show",
    )
    .await;
    assert_eq!(
        shown.props["same_content"],
        json!([{ "id": copy, "filename": "copy.png", "owner": "editor2" }])
    );
    let own = page(
        &mut uploader,
        &format!("/admin/media/{file}"),
        "Admin/Media/Show",
    )
    .await;
    assert_eq!(
        own.props["same_content"],
        json!([]),
        "an account that may not erase is told of no other account's file"
    );
}

/// Y9 (exploit): the usage list showed every holder's raw kind to whoever manages the file — an
/// administrator of files learnt that someone's unsaved working copy of an item they may not
/// see names it. Each place is shown only as its reader may see it; the copy's author sees it as
/// a working copy of the item, by name.
#[corlith_db::test]
async fn y9_the_usage_list_names_no_holder_its_reader_may_not_see(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    albums(ctx).await;
    let mut editor = editor(&app, "editor1").await;
    let file = file_id(&upload(&mut editor, "a.png", &png(), None).await);
    let send_album = send(
        &mut editor,
        Method::POST,
        "/admin/content/content/new/album",
        json!({ "title": "Secret plans", "published": false, "fields": {} }),
        "/admin/content/content/new/album",
    )
    .await;
    assert_eq!(
        send_album.status,
        StatusCode::FOUND,
        "{}",
        send_album.text()
    );
    let (album,): (uuid::Uuid,) = ctx
        .db
        .fetch_one(
            &corlith_db::sea_query::Query::select()
                .column("id")
                .from("entities")
                .and_where(corlith_db::sea_query::ExprTrait::eq(
                    corlith_db::sea_query::Expr::col("title"),
                    "Secret plans",
                ))
                .to_owned(),
        )
        .await
        .expect("the album");
    let album = ctx.entities.get_raw(album).await.expect("the album");
    let author = ctx
        .users
        .find_by_username("editor1")
        .await
        .expect("read")
        .expect("editor1");
    let author = ctx
        .access
        .principal_for(Some(author.id))
        .await
        .expect("principal");
    let mut fields = serde_json::Map::new();
    fields.insert(
        "cover".to_owned(),
        json!({ "file_id": file, "alt": "The plan" }),
    );
    corlith_kernel::editorial::working::save(
        ctx,
        &author,
        &corlith_kernel::editorial::working::Subject::Item {
            entity_type: name("content"),
            id: album.id,
        },
        "default",
        Some(album.revision_id),
        None,
        corlith_kernel::editorial::working::Draft {
            title: "Secret plans".to_owned(),
            published: false,
            fields,
        },
    )
    .await
    .expect("autosaved");
    role(ctx, "librarian", &["admin.access", MEDIA_ADMINISTER]).await;
    user(ctx, "librarian", &["librarian"]).await;
    let mut librarian = login(&app, "librarian").await;
    let shown = page(
        &mut librarian,
        &format!("/admin/media/{file}"),
        "Admin/Media/Show",
    )
    .await;
    let usage = shown.props["usage"].to_string();
    assert!(
        !usage.contains("working_copy") && !usage.contains("Secret plans"),
        "a working copy of an item the librarian may not see is told: {usage}"
    );
    assert!(
        shown.props["usage"]
            .as_array()
            .expect("usage")
            .iter()
            .any(|place| place["kind"] == "hidden" && place["live"] == false),
        "{usage}"
    );
    let shown = page(
        &mut editor,
        &format!("/admin/media/{file}"),
        "Admin/Media/Show",
    )
    .await;
    let mine = shown.props["usage"]
        .as_array()
        .expect("usage")
        .iter()
        .find(|place| place["kind"] == "working_copy")
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        mine["entity"]["title"], "Secret plans",
        "{}",
        shown.props["usage"]
    );
}

/// A site that existed before new sites got renditions keeps none, and whoever looks after its
/// files is told; one that said it wants none is left alone.
#[corlith_db::test]
async fn a_site_without_renditions_is_told_of_them(db: Db) {
    let app = common::app_with(db.clone(), |builder| builder).await;
    let config = &app.context().config;
    config
        .delete("system.module.renditions")
        .await
        .expect("as before");
    drop(app);
    for (given, suggests) in [(None, true), (Some(json!({ "renditions": [] })), false)] {
        let app = common::app_with(db.clone(), |builder| {
            builder.settings(|settings| {
                if let Some(given) = given {
                    settings.media = serde_json::from_value(given).expect("media settings");
                }
            })
        })
        .await;
        let ctx = app.context();
        if suggests {
            role(ctx, "librarian", &["admin.access", MEDIA_ADMINISTER]).await;
            role(ctx, "uploader", &["admin.access", "media.upload"]).await;
            user(ctx, "librarian", &["librarian"]).await;
            user(ctx, "uploader", &["uploader"]).await;
        }
        assert!(ctx.media.settings().renditions.is_empty());
        for (who, told) in [("librarian", suggests), ("uploader", false)] {
            let mut client = login(&app, who).await;
            let library = page(&mut client, "/admin/media", "Admin/Media/Index").await;
            let told_of = library.props["suggested_renditions"].as_str();
            assert_eq!(told_of.is_some(), told, "{who}");
        }
    }
}

// -- originals found missing (thirty-ninth review AF8) -----------------------------------------

/// Thirty-ninth review AF8 (a test it named as missing): the dashboard says that a file's stored
/// bytes are gone.
#[corlith_db::test]
async fn af8_the_dashboard_says_that_a_files_bytes_are_missing(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let id = file_id(&upload(&mut root, "a.png", &png(), None).await);
    let file = ctx
        .media
        .files()
        .get(id.parse().expect("uuid"))
        .await
        .expect("uploaded");
    ctx.media
        .files()
        .look_again_at(&file.backend, file.storage_key.as_str(), file.id)
        .await
        .expect("a look recorded");
    ctx.media
        .media()
        .service
        .storages()
        .get(&file.backend)
        .expect("its store")
        .delete(&file.storage_key)
        .await
        .expect("the bytes are gone");
    ctx.media
        .remove_objects(ctx)
        .await
        .expect("the removal job");
    let dashboard = page(&mut root, "/admin", "Admin/Dashboard").await;
    let warnings = dashboard.props["warnings"].to_string();
    assert!(
        warnings.contains("missing their stored bytes"),
        "{warnings}"
    );
}

/// A film elsewhere is a link until its service is allowed; then a page of this site frames that
/// service and nothing else, for films this site named only, and for as long as it is allowed.
#[corlith_db::test]
async fn films_of_outside_services_play_only_where_allowed(db: Db) {
    use corlith_kernel::plugin_public::documents::{Shown, prepare};
    const WATCH: &str = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";
    let app = app(db).await;
    let ctx = app.context();
    let film = |address: &str| {
        let document = json!({
            "version": corlith_plugin::ui::UI_VERSION, "title": "Films",
            "body": [{ "type": "video", "title": "Talk", "src": address }],
        });
        async move {
            let document = serde_json::from_value(document).expect("a document");
            let ready = prepare(ctx, &name("films"), None, &document, Shown::ToVisitors).await;
            ready.expect("prepared")["body"][0]["film"].clone()
        }
    };
    assert_eq!(film(WATCH).await, Value::Null, "off until it is allowed");

    // Who only uploads may not allow one, nor may a service be made up.
    let allow = |services: Value| json!({ "services": services });
    let films = "/admin/media/films";
    let mut ed = editor(&app, "editor1").await;
    let response = send(
        &mut ed,
        Method::PUT,
        films,
        allow(json!(["youtube"])),
        "/admin/media",
    )
    .await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    assert_eq!(film(WATCH).await, Value::Null);
    role(ctx, "librarian", &["admin.access", MEDIA_ADMINISTER]).await;
    user(ctx, "librarian", &["librarian"]).await;
    let mut librarian = login(&app, "librarian").await;
    let evil = allow(json!(["evil.example"]));
    send(&mut librarian, Method::PUT, films, evil, "/admin/media").await;
    assert_eq!(film(WATCH).await, Value::Null);
    let youtube = allow(json!(["youtube"]));
    let response = send(&mut librarian, Method::PUT, films, youtube, "/admin/media").await;
    assert_redirect(&response, 303, "/admin/media");

    let shown = film(WATCH).await;
    assert_eq!(shown["service"], "YouTube");
    assert_eq!(
        film("https://vimeo.com/76979871").await,
        Value::Null,
        "not this one"
    );
    let src = shown["src"].as_str().expect("an address").to_owned();
    assert!(
        src.starts_with("/files/films/youtube/aqz-KE-bpKQ?sig="),
        "{src}"
    );
    let mut anyone = visitor(&app).await;
    let framed = anyone.get(&src).await;
    assert_eq!(framed.status, StatusCode::OK);
    let policy = framed
        .header("content-security-policy")
        .expect("a policy")
        .to_owned();
    assert!(policy.starts_with("default-src 'none'; "), "{policy}");
    assert!(policy.contains("frame-src https://www.youtube-nocookie.com; frame-ancestors 'self'"));
    assert_eq!(framed.header("x-frame-options"), Some("SAMEORIGIN"));
    assert_eq!(framed.header("cache-control"), Some("no-store"));
    assert_eq!(framed.header("set-cookie"), None);
    assert!(
        framed
            .text()
            .contains("https://www.youtube-nocookie.com/embed/aqz-KE-bpKQ?")
    );
    // The pages of the site name no other host.
    let home = anyone.get("/login").await;
    let policy = home.header("content-security-policy").expect("a policy");
    assert!(!policy.contains("youtube"), "{policy}");
    assert_eq!(home.header("x-frame-options"), Some("DENY"));

    // Another film with this one's signature, none at all, and a service not allowed.
    let signature = src.split_once('?').expect("signed").1;
    for refused in [
        format!("/files/films/youtube/dQw4w9WgXcQ?{signature}"),
        "/files/films/youtube/aqz-KE-bpKQ".to_owned(),
        format!("/files/films/vimeo/76979871?{signature}"),
        format!("/files/films/youtube/%22%3E%3Cscript%3E?{signature}"),
    ] {
        assert_eq!(
            anyone.get(&refused).await.status,
            StatusCode::NOT_FOUND,
            "{refused}"
        );
    }
    send(
        &mut librarian,
        Method::PUT,
        films,
        allow(json!([])),
        "/admin/media",
    )
    .await;
    assert_eq!(film(WATCH).await, Value::Null);
    assert_eq!(
        anyone.get(&src).await.status,
        StatusCode::NOT_FOUND,
        "gone at once"
    );
}
