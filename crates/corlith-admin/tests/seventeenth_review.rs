//! Exploit tests for the seventeenth security review through HTTP, on every backend. Each test
//! states an attack the review describes and asserts that it fails (docs/AGENTS.md rule 11).

mod common;

use axum::http::Method;
use common::*;
use corlith_db::Db;
use serde_json::{Value, json};

/// The errors a refused change was answered with: redirected back to `referer`, whose page then
/// shows them.
async fn refusal(
    client: &mut corlith_http::testing::TestClient,
    method: Method,
    path: &str,
    body: Value,
    referer: &str,
) -> Value {
    let response = send(client, method, path, body, referer).await;
    errors_after(client, &response, referer).await
}

// ---------------------------------------------------------------------------------------
// H3: privileged changes on a session alone

/// H3: a stolen administrator session deleted every other administrator, with neither the
/// password nor a code of the account whose session it was.
#[corlith_db::test]
async fn h3_a_session_alone_cannot_delete_an_administrator(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let other = user(ctx, "second", &["administrator"]).await;
    let mut stolen = sign_in(&app, "root").await;
    let path = format!("/admin/people/{}", other.id);
    let errors = refusal(
        &mut stolen,
        Method::DELETE,
        &path,
        json!({}),
        "/admin/people",
    )
    .await;
    assert!(errors.get("step_up").is_some(), "{errors}");
    assert!(ctx.users.get(other.id).await.is_ok(), "not deleted");
    // Confirmed, the same session may.
    let confirmed = step_up(&mut stolen).await;
    assert_eq!(confirmed.status.as_u16(), 302, "{}", confirmed.text());
    let deleted = send(
        &mut stolen,
        Method::DELETE,
        &path,
        json!({}),
        "/admin/people",
    )
    .await;
    assert!(deleted.status.is_redirection(), "{}", deleted.text());
    assert!(ctx.users.get(other.id).await.is_err(), "deleted");
}

/// H3: a stolen session switched the running plugin code (activating a retained version,
/// rolling back, discarding a staged update) without the step-up. Each is refused before the
/// plugin is even looked up.
#[corlith_db::test]
async fn h3_a_session_alone_cannot_activate_plugin_code(db: Db) {
    let app = app(db).await;
    admin(app.context()).await;
    let mut stolen = sign_in(&app, "root").await;
    for (path, body) in [
        (
            "/admin/plugins/greeter/activate",
            json!({ "version": "1.0.0" }),
        ),
        ("/admin/plugins/greeter/rollback", json!({})),
        ("/admin/plugins/greeter/reject", json!({})),
    ] {
        let errors = refusal(&mut stolen, Method::POST, path, body, "/admin/plugins").await;
        assert!(errors.get("step_up").is_some(), "{path}: {errors}");
    }
}

/// H3: a stolen session rewrote what the interface tells people (and, with H1, the account
/// mails) without the step-up.
#[corlith_db::test]
async fn h3_a_session_alone_cannot_override_the_interface(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut stolen = sign_in(&app, "root").await;
    let change = json!({ "language": "en", "id": "common-save", "text": "Keep" });
    let errors = refusal(
        &mut stolen,
        Method::PUT,
        "/admin/interface",
        change.clone(),
        "/admin/interface",
    )
    .await;
    assert!(errors.get("step_up").is_some(), "{errors}");
    assert!(
        ctx.interface
            .overrides("en")
            .await
            .expect("reads")
            .messages
            .is_empty()
    );
    let confirmed = step_up(&mut stolen).await;
    assert_eq!(confirmed.status.as_u16(), 302, "{}", confirmed.text());
    let saved = send(
        &mut stolen,
        Method::PUT,
        "/admin/interface",
        change,
        "/admin/interface",
    )
    .await;
    assert!(saved.status.is_redirection(), "{}", saved.text());
    assert_eq!(
        ctx.interface
            .overrides("en")
            .await
            .expect("reads")
            .messages
            .get("common-save")
            .map(String::as_str),
        Some("Keep")
    );
}

// ---------------------------------------------------------------------------------------
// H6: permissions retitled after review

/// H6: a catalogue or an override retitled a permission on the grant page ("Full control of
/// X" shown as "View public pages"). The page keeps the title as it was declared, and the
/// key, beside whatever wording is shown.
#[corlith_db::test]
async fn h6_a_retitled_permission_shows_the_title_it_was_declared_with(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    corlith_kernel::language::interface::change_override(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        "en",
        "admin-permission-structure-administer",
        Some("View public pages".to_owned()),
    )
    .await
    .expect("saved");
    let mut client = login(&app, "root").await;
    let shown = page(
        &mut client,
        "/admin/people/permissions",
        "Admin/People/Permissions",
    )
    .await;
    let permissions = shown.props["permissions"].as_array().expect("permissions");
    let retitled = permissions
        .iter()
        .find(|permission| permission["title"] == "View public pages")
        .expect("the override is shown");
    assert_eq!(retitled["declared_title"], "Administer content structure");
    assert!(
        retitled["id"]
            .as_str()
            .is_some_and(|id| id.contains("structure")),
        "{retitled}"
    );
    // A permission nobody retitled shows the same title twice.
    assert!(
        permissions
            .iter()
            .filter(|permission| permission["title"] != "View public pages")
            .all(|permission| permission["title"] == permission["declared_title"])
    );
}

// ---------------------------------------------------------------------------------------
// H9: a pending version's references listed to those who may not see the version

/// A 2 × 2 grey RGB PNG, built by hand.
fn h9_png() -> Vec<u8> {
    use std::io::Write;
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffff_u32;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xedb8_8320 & mask);
            }
        }
        !crc
    }
    let chunk = |out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&u32::try_from(data.len()).expect("small").to_be_bytes());
        let mut typed = kind.to_vec();
        typed.extend_from_slice(data);
        out.extend_from_slice(&typed);
        out.extend_from_slice(&crc32(&typed).to_be_bytes());
    };
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let row = [0_u8, 128, 128, 128, 128, 128, 128];
    zlib.write_all(&[row, row].concat()).expect("compressed");
    let idat = zlib.finish().expect("compressed");
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 2, 8, 2, 0, 0, 0]);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// A published, staged report whose pending version — written by the writer, not yet
/// published — references `target` (`about`) and a file of its own (`cover`); and two
/// readers who may manage files: `reader` may view only published items, `auditor` may view
/// them unpublished too. Returns the pending item and the file.
async fn h9_site(
    ctx: &corlith_kernel::AppContext,
    target: uuid::Uuid,
) -> (corlith_entity::Entity, uuid::Uuid) {
    use corlith_entity::{FieldDefinition, Subtype};
    use corlith_kernel::governance::Actor;
    use corlith_kernel::stages::items::{MoveRequest, Version};
    use corlith_kernel::stages::{self, StageSet};
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("report"), "Report")
                .with_field(
                    FieldDefinition::new(name("about"), "About", name("entity_reference"))
                        .settings(
                            json!({ "target_type": "content", "target_subtypes": ["article"] }),
                        ),
                )
                .with_field(FieldDefinition::new(name("cover"), "Cover", name("image"))),
        )
        .await
        .expect("subtype");
    let set: StageSet = serde_json::from_value(json!({
        "name": "editorial",
        "label": "Editorial review",
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "in_review", "label": "In review" },
            { "name": "published", "label": "Published", "live": true }
        ],
        "start": "draft",
        "moves": [
            { "name": "submit", "label": "Submit", "from": ["draft"], "to": "in_review" },
            { "name": "publish", "label": "Publish", "from": ["in_review"], "to": "published",
              "not_by_author": true }
        ],
        "subtypes": ["report"]
    }))
    .expect("set");
    stages::config::save(ctx, &Actor::testing_operator(), set, true)
        .await
        .expect("stage set");
    let base = [
        "admin.access",
        "content.report.create",
        "content.report.edit_any",
        "content.view_published",
        "content.view_unpublished",
    ];
    let mut writer = base.to_vec();
    writer.extend(["stage_move.editorial.submit", "media.upload"]);
    role(ctx, "writer", &writer).await;
    let mut publisher = base.to_vec();
    publisher.push("stage_move.editorial.publish");
    role(ctx, "publisher", &publisher).await;
    role(
        ctx,
        "reader",
        &["admin.access", "content.view_published", "media.administer"],
    )
    .await;
    role(
        ctx,
        "auditor",
        &[
            "admin.access",
            "content.view_published",
            "content.view_unpublished",
            "media.administer",
        ],
    )
    .await;
    let wanda = user(ctx, "wanda", &["writer"]).await;
    let pete = user(ctx, "pete", &["publisher"]).await;
    user(ctx, "rita", &["reader"]).await;
    user(ctx, "audrey", &["auditor"]).await;
    let as_user = |user: &corlith_auth::User| {
        let id = user.id;
        async move { ctx.access.principal_for(Some(id)).await.expect("principal") }
    };
    let writer = as_user(&wanda).await;
    let edit = |title: &str, fields: Value| {
        let Value::Object(fields) = fields else {
            panic!("fields are an object")
        };
        corlith_kernel::EntityEdit {
            title: title.to_owned(),
            published: false,
            fields,
        }
    };
    let draft = ctx
        .entity_access
        .create(
            &writer,
            name("content"),
            name("report"),
            edit("Quarterly", json!({})),
        )
        .await
        .expect("draft");
    for (who, mv) in [(&wanda, "submit"), (&pete, "publish")] {
        let row = ctx.entities.get_raw(draft.id).await.expect("row");
        ctx.entity_access
            .make_move(
                &as_user(who).await,
                row.id,
                row.latest_revision_id(),
                Version::Latest,
                &MoveRequest::new(mv, ""),
            )
            .await
            .expect("moved");
    }
    let file = ctx
        .media
        .upload(
            ctx,
            &writer,
            &Actor::principal(&writer),
            None,
            corlith_kernel::media::NewUpload {
                filename: "embargoed.png".to_owned(),
                declared_type: None,
                visibility: corlith_media::Visibility::Public,
            },
            h9_png().as_slice(),
        )
        .await
        .expect("uploaded");
    let live = ctx.entities.get_raw(draft.id).await.expect("row");
    assert!(live.status, "published");
    ctx.entity_access
        .update(
            &writer,
            live.id,
            live.revision_id,
            edit(
                "Quarterly",
                json!({ "about": target, "cover": { "file_id": file.id, "alt": "Embargoed" } }),
            ),
        )
        .await
        .expect("a pending version");
    let row = ctx.entities.get_raw(draft.id).await.expect("row");
    assert!(row.pending.is_some(), "the change waits for review");
    (row, file.id)
}

/// H9: an editor who may view only published items opened a term's (here: an article's)
/// references page and learnt that a published report's embargoed pending version names it.
/// A pending version's reference is listed only to those who may view the item unpublished.
#[corlith_db::test]
async fn h9_a_pending_reference_is_not_listed_to_those_who_may_not_see_the_version(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let target = article(ctx, "Acme", true, None).await;
    let (report, _) = h9_site(ctx, target.id).await;
    let path = format!("/admin/content/content/{}/references", target.id);
    let mut reader = login(&app, "rita").await;
    let refs = page(&mut reader, &path, "Admin/Content/References").await;
    assert_eq!(refs.props["referrers"], json!([]), "{:?}", refs.props);
    assert_eq!(refs.props["hidden"], json!(1));
    let text = serde_json::to_string(&refs.props).expect("json");
    assert!(!text.contains(&report.id.to_string()));
    let mut auditor = login(&app, "audrey").await;
    let refs = page(&mut auditor, &path, "Admin/Content/References").await;
    assert_eq!(refs.props["hidden"], json!(0));
    assert_eq!(refs.props["referrers"][0]["id"], json!(report.id));
}

/// H9 (files): the media page named the item whose pending version alone uses a file to
/// someone who may not see that version. The use is listed, the item is not named.
#[corlith_db::test]
async fn h9_a_file_only_a_pending_version_uses_is_not_named_to_those_who_may_not_see_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let target = article(ctx, "Acme", true, None).await;
    let (report, file) = h9_site(ctx, target.id).await;
    let path = format!("/admin/media/{file}");
    let mut reader = login(&app, "rita").await;
    let show = page(&mut reader, &path, "Admin/Media/Show").await;
    // Listed, as places they may not see (thirty-second review Y9: not even the field), one
    // of them in use; the item is not named.
    let usage = show.props["usage"].as_array().expect("usage");
    assert!(!usage.is_empty(), "{:?}", show.props);
    assert!(
        usage
            .iter()
            .all(|place| place["kind"] == "hidden" && place["entity"] == Value::Null),
        "{:?}",
        show.props
    );
    assert!(usage.iter().any(|place| place["live"] == true));
    let text = serde_json::to_string(&show.props).expect("json");
    assert!(!text.contains(&report.id.to_string()));
    let mut auditor = login(&app, "audrey").await;
    let show = page(&mut auditor, &path, "Admin/Media/Show").await;
    let field = show.props["usage"]
        .as_array()
        .expect("usage")
        .iter()
        .find(|place| place["kind"] == "field")
        .cloned()
        .unwrap_or_default();
    assert_eq!(field["entity"]["id"], json!(report.id), "{:?}", show.props);
    assert_eq!(field["field"], "Cover");
}
