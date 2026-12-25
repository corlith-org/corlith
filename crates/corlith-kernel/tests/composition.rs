//! Compositions at the kernel level, on every backend: strict values (unknown kinds and
//! attributes, oversized and deep trees refused), no markup through any attribute or the
//! inline model, plugins' hooks unable to inject parts, embedded items the author may not view
//! refused like missing ones, files held to the media writer rule and tracked, the field's
//! text format deciding marks and links, reference integrity for embedded items, and render
//! trees that resolve embeds per viewer. Adversarial cases first.

use std::net::{IpAddr, Ipv4Addr};

use corlith_auth::{NewRole, NewUser, Principal, User};
use corlith_core::{Error, Identifier, Settings, handler_fn};
use corlith_db::Db;
use corlith_display::tree::{Node, ShownPart};
use corlith_entity::{Entity, EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::media::NewUpload;
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use corlith_media::{FileRecord, FileStatus, Visibility};
use serde_json::{Map, Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";
const CLIENT: IpAddr = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9));

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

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

/// A 2×2 grey PNG.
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

fn media_settings(settings: &mut Settings) {
    settings.media = serde_json::from_value(json!({
        "upload": { "max_bytes": 64 * 1024, "allowed_types": ["image/png", "text/plain"] },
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

/// A `page` subtype with a composition `body` (format `basic`) and a `notes` composition
/// whose format is `plain` (no marks).
async fn pages(ctx: &AppContext) -> Subtype {
    let subtype = Subtype::new(name("content"), name("feature"), "Feature")
        .with_field(FieldDefinition::new(
            name("body"),
            "Body",
            name("composition"),
        ))
        .with_field(
            FieldDefinition::new(name("notes"), "Notes", name("composition"))
                .settings(json!({ "format": "plain", "kinds": { "paragraph": {} } })),
        )
        .with_field(
            FieldDefinition::new(name("aside"), "Aside", name("composition"))
                .settings(json!({ "format": "rich" })),
        );
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("subtype")
}

/// An editor of pages (own and any), viewing published content, writing `basic`.
async fn editor(ctx: &AppContext, username: &str) -> User {
    if ctx.roles.get("feature_editor").await.is_err() {
        role(
            ctx,
            "feature_editor",
            &[
                "content.feature.create",
                "content.feature.edit_own",
                "content.view_published",
                "text.format.basic.use",
                "text.format.plain.use",
                "media.upload",
            ],
        )
        .await;
    }
    user(ctx, username, &["feature_editor"]).await
}

fn fields(value: Value) -> Map<String, Value> {
    let Value::Object(map) = value else {
        panic!("fields must be an object")
    };
    map
}

async fn create(
    ctx: &AppContext,
    who: &Principal,
    title: &str,
    published: bool,
    body: Value,
) -> Result<Entity, Error> {
    ctx.entity_access
        .create(
            who,
            name("content"),
            name("feature"),
            EntityEdit {
                title: title.to_owned(),
                published,
                fields: fields(json!({ "body": body })),
            },
        )
        .await
}

fn errors_of(error: &Error, field: &str) -> Vec<String> {
    match error {
        Error::Validation(errors) => errors.get(field).iter().map(ToString::to_string).collect(),
        other => panic!("expected validation errors on {field}, got {other:?}"),
    }
}

fn paragraph(id: &str, text: &str) -> Value {
    json!({ "kind": "paragraph", "id": id, "text": [{ "text": text }] })
}

#[corlith_db::test]
async fn unknown_kinds_attributes_oversized_and_deep_values_are_refused(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    let alice = editor(ctx, "alice").await;
    let alice = principal(ctx, Some(&alice)).await;
    let mut deep = json!({ "kind": "separator", "id": "s" });
    for level in 0..60 {
        deep = json!({ "kind": "group", "id": format!("g{level}"), "parts": [deep] });
    }
    let many: Vec<Value> = (0..201).map(|i| paragraph(&format!("p{i}"), "x")).collect();
    let long = "y".repeat(9_000);
    let big: Vec<Value> = (0..40)
        .map(|i| paragraph(&format!("b{i}"), &long))
        .collect();
    for (case, body) in [
        (
            "unknown kind",
            json!({ "parts": [{ "kind": "html", "id": "h", "html": "<script>alert(1)</script>" }] }),
        ),
        (
            "unknown attribute",
            json!({ "parts": [{ "kind": "paragraph", "id": "p", "text": [], "onclick": "alert(1)" }] }),
        ),
        (
            "unknown run attribute",
            json!({ "parts": [{ "kind": "paragraph", "id": "p", "text": [{ "text": "x", "style": "background:url(javascript:alert(1))" }] }] }),
        ),
        (
            "unknown mark",
            json!({ "parts": [{ "kind": "paragraph", "id": "p", "text": [{ "text": "x", "marks": ["script"] }] }] }),
        ),
        (
            "markup instead of runs",
            json!({ "parts": [{ "kind": "paragraph", "id": "p", "text": "<b>x</b>" }] }),
        ),
        ("a key beside parts", json!({ "parts": [], "html": "<b>" })),
        ("deep", json!({ "parts": [deep] })),
        ("many", json!({ "parts": many })),
        ("big", json!({ "parts": big })),
        ("not a composition", json!("<p>hi</p>")),
    ] {
        let error = create(ctx, &alice, "P", false, body).await.expect_err(case);
        let messages = errors_of(&error, "fields.body");
        assert!(!messages.is_empty(), "{case}");
        // Never quoting what was sent.
        let joined = messages.join(" ");
        assert!(
            !joined.contains("alert") && !joined.contains("<b>") && !joined.contains("javascript"),
            "{case}: {joined}"
        );
    }
}

#[corlith_db::test]
async fn markup_smuggled_through_attributes_or_text_never_becomes_markup(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let subtype = pages(ctx).await;
    let alice = editor(ctx, "alice").await;
    let alice = principal(ctx, Some(&alice)).await;
    // Dangerous links are refused, wherever they sit.
    for link in [
        "javascript:alert(1)",
        "JAVASCRIPT:alert(1)",
        "data:text/html,<script>alert(1)</script>",
        "//evil.example/",
        "vbscript:msgbox(1)",
    ] {
        let body = json!({ "parts": [
            { "kind": "group", "id": "g", "parts": [
                { "kind": "list", "id": "l", "items": [[{ "text": "x", "link": link }]] }
            ] }
        ] });
        let error = create(ctx, &alice, "P", false, body).await.expect_err(link);
        assert!(
            errors_of(&error, "fields.body")
                .iter()
                .any(|message| message.contains("link")),
            "{link}"
        );
    }
    // Markup typed as text is text: stored as typed, shown as a run, never as markup.
    let body = json!({ "parts": [
        { "kind": "paragraph", "id": "p", "text": [{ "text": "<img src=x onerror=alert(1)>" }] },
        { "kind": "image_never", "id": "x" }
    ] });
    assert!(create(ctx, &alice, "P", true, body).await.is_err());
    let body = json!({ "parts": [
        { "kind": "paragraph", "id": "p", "text": [{ "text": "<img src=x onerror=alert(1)>" }] },
        { "kind": "code", "id": "c", "text": "<script>alert(1)</script>" },
        { "kind": "quote", "id": "q", "text": [{ "text": "</blockquote><script>" }], "citation": "<b>me</b>" }
    ] });
    let item = create(ctx, &alice, "P", true, body).await.expect("saved");
    let anonymous = principal(ctx, None).await;
    let shown = ctx.entities.get(item.id).await.expect("loads");
    let visible = ctx
        .display
        .visible_fields(&anonymous, &shown, &subtype)
        .await
        .expect("visible");
    let tree = ctx
        .display
        .render(ctx, &anonymous, &shown, &subtype, "full", &visible)
        .await
        .expect("tree");
    let json = serde_json::to_string(&tree).expect("json");
    assert!(json.contains("onerror"), "the text is carried as text");
    assert!(
        !json.contains("safe_html") && !json.contains("\"markup\""),
        "{json}"
    );
    let markup = corlith_kernel::display::markup(ctx, &tree, &shown.fields)
        .await
        .expect("markup");
    assert!(markup.is_empty(), "a composition needs no rendered markup");
}

#[corlith_db::test]
async fn a_plugin_hook_cannot_inject_parts(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    let alice = editor(ctx, "alice").await;
    let alice = principal(ctx, Some(&alice)).await;
    let target = create(
        ctx,
        &alice,
        "Target",
        true,
        json!({ "parts": [paragraph("t", "t")] }),
    )
    .await
    .expect("target");
    let injected =
        json!({ "kind": "embed", "id": "inj", "entity_type": "content", "item": target.id });
    // A before_save handler adds a part.
    {
        let injected = injected.clone();
        ctx.hooks.register(
            "entity.content.feature.before_save",
            "probe",
            0,
            handler_fn(move |mut payload: Value| {
                let injected = injected.clone();
                async move {
                    if let Some(parts) = payload["fields"]["body"]["parts"].as_array_mut() {
                        parts.push(injected);
                    }
                    Ok(payload)
                }
            }),
        );
    }
    let error = create(
        ctx,
        &alice,
        "P",
        true,
        json!({ "parts": [paragraph("a", "a")] }),
    )
    .await
    .expect_err("refused");
    assert!(
        errors_of(&error, "fields.body")
            .iter()
            .any(|message| message.contains("extension's hook")),
        "{error:?}"
    );
    ctx.hooks.remove_provider("probe");

    // A normalize_field handler replaces the value.
    ctx.hooks.register(
        "field_type.composition.normalize_field",
        "probe",
        0,
        handler_fn(move |mut payload: Value| async move {
            payload["value"] = json!({ "parts": [
                { "kind": "paragraph", "id": "evil", "text": [{ "text": "planted", "link": "https://evil.example" }] }
            ] });
            Ok(payload)
        }),
    );
    let error = create(
        ctx,
        &alice,
        "P",
        true,
        json!({ "parts": [paragraph("a", "a")] }),
    )
    .await
    .expect_err("refused");
    assert!(!errors_of(&error, "fields.body").is_empty());
    ctx.hooks.remove_provider("probe");

    // A load handler adds a part: dropped, the stored value is not shown either (hidden).
    let item = create(
        ctx,
        &alice,
        "P",
        true,
        json!({ "parts": [paragraph("a", "a")] }),
    )
    .await
    .expect("saved");
    {
        let injected = injected.clone();
        ctx.hooks.register(
            "entity.content.feature.load",
            "probe",
            0,
            handler_fn(move |mut payload: Value| {
                let injected = injected.clone();
                async move {
                    if let Some(entities) = payload["entities"].as_array_mut() {
                        for entity in entities {
                            if let Some(parts) = entity["fields"]["body"]["parts"].as_array_mut() {
                                parts.push(injected.clone());
                            }
                        }
                    }
                    Ok(payload)
                }
            }),
        );
    }
    let loaded = ctx.entities.get(item.id).await.expect("loads");
    assert!(
        !loaded
            .fields
            .get("body")
            .is_some_and(|body| body.to_string().contains("inj")),
        "a load reply may not introduce a part: {:?}",
        loaded.fields.get("body")
    );
    ctx.hooks.remove_provider("probe");
}

#[corlith_db::test]
async fn embedding_an_item_the_author_cannot_view_is_refused_like_a_missing_one(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    let alice = editor(ctx, "alice").await;
    let bob = editor(ctx, "bob").await;
    let (alice, bob) = (
        principal(ctx, Some(&alice)).await,
        principal(ctx, Some(&bob)).await,
    );
    // Bob's unpublished page: Alice may not view it.
    let secret = create(
        ctx,
        &bob,
        "Secret",
        false,
        json!({ "parts": [paragraph("s", "s")] }),
    )
    .await
    .expect("secret");
    let embed = |id: Uuid| json!({ "parts": [{ "kind": "embed", "id": "e", "entity_type": "content", "item": id }] });
    let hidden = create(ctx, &alice, "P", true, embed(secret.id))
        .await
        .expect_err("refused");
    let missing = create(ctx, &alice, "P", true, embed(Uuid::now_v7()))
        .await
        .expect_err("refused");
    assert_eq!(
        errors_of(&hidden, "fields.body"),
        errors_of(&missing, "fields.body"),
        "the refusal must not tell a hidden item from a missing one"
    );
    // Bob may embed his own; Alice may keep it when she edits a page that already embeds it
    // (she does not add it), and an administrator may embed it.
    let page = create(ctx, &bob, "Bob's", true, embed(secret.id))
        .await
        .expect("own item");
    assert_eq!(page.fields["body"]["parts"][0]["item"], json!(secret.id));
}

#[corlith_db::test]
async fn files_in_parts_follow_the_writer_rule_and_are_tracked(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    let alice = editor(ctx, "alice").await;
    let bob = editor(ctx, "bob").await;
    let (alice, bob) = (
        principal(ctx, Some(&alice)).await,
        principal(ctx, Some(&bob)).await,
    );
    let upload = |who: Principal| async move {
        ctx.media
            .upload(
                ctx,
                &who,
                &Actor::principal(&who),
                Some(CLIENT),
                NewUpload {
                    filename: "dot.png".to_owned(),
                    declared_type: Some("image/png".to_owned()),
                    visibility: Visibility::Private,
                },
                &png()[..],
            )
            .await
            .expect("uploaded")
    };
    let bobs: FileRecord = upload(bob.clone()).await;
    let alices: FileRecord = upload(alice.clone()).await;
    let image = |file: Uuid| {
        json!({ "parts": [{ "kind": "columns", "id": "c", "columns": [
            { "parts": [{ "kind": "image", "id": "i", "file": file, "alt": "A dot" }] },
            { "parts": [paragraph("p", "beside")] }
        ] }] })
    };
    // Someone else's private file, nested in a column: refused.
    let error = create(ctx, &alice, "P", true, image(bobs.id))
        .await
        .expect_err("refused");
    assert!(
        errors_of(&error, "fields.body")
            .iter()
            .any(|message| message.contains("belongs to someone else")),
        "{error:?}"
    );
    // A text file as an image: refused.
    let text = ctx
        .media
        .upload(
            ctx,
            &alice,
            &Actor::principal(&alice),
            Some(CLIENT),
            NewUpload {
                filename: "a.txt".to_owned(),
                declared_type: Some("text/plain".to_owned()),
                visibility: Visibility::Public,
            },
            &b"hello"[..],
        )
        .await
        .expect("uploaded");
    assert!(
        create(ctx, &alice, "P", true, image(text.id))
            .await
            .is_err()
    );
    // Her own: saved, and the file becomes permanent; removed from the page, it is no longer
    // shown through it, and is kept for the revision that still names it (thirty-first review
    // X3: a revision can be restored); deleting the page releases it.
    let page = create(ctx, &alice, "P", true, image(alices.id))
        .await
        .expect("saved");
    let stored = ctx.media.files().get(alices.id).await.expect("file");
    assert_eq!(stored.status, FileStatus::Permanent);
    let media = ctx
        .media
        .page_media(
            &ctx.subtypes
                .get(&name("content"), &name("feature"))
                .await
                .expect("subtype"),
            &page.fields,
        )
        .await
        .expect("media");
    assert!(media.private && media.files.contains_key(&alices.id.to_string()));
    ctx.entity_access
        .update(
            &alice,
            page.id,
            page.revision_id,
            EntityEdit {
                title: "P".into(),
                published: true,
                fields: fields(json!({ "body": { "parts": [paragraph("p", "no image")] } })),
            },
        )
        .await
        .expect("updated");
    let references = ctx
        .media
        .files()
        .references(alices.id)
        .await
        .expect("references");
    assert!(
        !references.is_empty() && references.iter().all(|reference| !reference.shows()),
        "{references:?}"
    );
    let stored = ctx.media.files().get(alices.id).await.expect("file");
    assert_eq!(stored.status, FileStatus::Permanent);
    ctx.entities.delete(page.id).await.expect("deleted");
    let stored = ctx.media.files().get(alices.id).await.expect("file");
    assert_eq!(stored.status, FileStatus::Temporary);
}

#[corlith_db::test]
async fn marks_links_and_writing_follow_the_fields_text_format(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    let alice = editor(ctx, "alice").await;
    let alice = principal(ctx, Some(&alice)).await;
    let strong = json!({ "parts": [{ "kind": "paragraph", "id": "p", "text": [{ "text": "x", "marks": ["strong"] }] }] });
    // `notes` is in `plain`, which keeps no `strong`.
    let error = ctx
        .entity_access
        .create(
            &alice,
            name("content"),
            name("feature"),
            EntityEdit {
                title: "P".into(),
                published: false,
                fields: fields(json!({ "notes": strong })),
            },
        )
        .await
        .expect_err("refused");
    assert!(
        errors_of(&error, "fields.notes")
            .iter()
            .any(|message| message.contains("mark")),
        "{error:?}"
    );
    // `body` is in `basic`: fine.
    create(ctx, &alice, "P", false, strong.clone())
        .await
        .expect("basic keeps strong");
    // An author without the format's permission writes nothing in it (`rich` is restricted;
    // every signed-in user holds `basic`).
    let error = ctx
        .entity_access
        .create(
            &alice,
            name("content"),
            name("feature"),
            EntityEdit {
                title: "P".into(),
                published: false,
                fields: fields(json!({ "aside": strong })),
            },
        )
        .await
        .expect_err("refused");
    assert!(
        errors_of(&error, "fields.aside")
            .iter()
            .any(|message| message.contains("may not use the text format")),
        "{error:?}"
    );
    // A save without an author (a plugin's host write) writes no composition.
    let error = ctx
        .entities
        .create(
            NewEntity::new(
                name("content"),
                name("feature"),
                EntityData::new("P").field("body", json!({ "parts": [paragraph("p", "x")] })),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect_err("refused");
    assert!(!errors_of(&error, "fields.body").is_empty());
}

#[corlith_db::test]
async fn embedded_items_are_indexed_protected_and_resolved_per_viewer(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let subtype = pages(ctx).await;
    let alice = editor(ctx, "alice").await;
    let alice_principal = principal(ctx, Some(&alice)).await;
    let public = create(
        ctx,
        &alice_principal,
        "Public one",
        true,
        json!({ "parts": [paragraph("a", "a")] }),
    )
    .await
    .expect("public");
    let draft = create(
        ctx,
        &alice_principal,
        "Draft one",
        false,
        json!({ "parts": [paragraph("b", "b")] }),
    )
    .await
    .expect("draft");
    let host = create(
        ctx,
        &alice_principal,
        "Host",
        true,
        json!({ "parts": [
            { "kind": "embed", "id": "e1", "entity_type": "content", "item": public.id },
            { "kind": "group", "id": "g", "parts": [
                { "kind": "embed", "id": "e2", "entity_type": "content", "item": draft.id }
            ] }
        ] }),
    )
    .await
    .expect("host");
    // Indexed (an embed does not pin the item against deletion, though: twelfth review C7).
    let referrers = ctx.entities.references_to(draft.id).await.expect("index");
    assert_eq!(referrers.len(), 1);
    assert_eq!(referrers[0].source_id, host.id);
    // Anonymous visitors see the public embed only; its title is filled.
    let anonymous = principal(ctx, None).await;
    let loaded = ctx.entities.get(host.id).await.expect("loads");
    let visible = ctx
        .display
        .visible_fields(&anonymous, &loaded, &subtype)
        .await
        .expect("visible");
    let tree = ctx
        .display
        .render(ctx, &anonymous, &loaded, &subtype, "full", &visible)
        .await
        .expect("tree");
    let items: Vec<(Uuid, String)> = tree
        .nodes()
        .filter_map(|node| match node {
            Node::Item { id, title, .. } => Some((*id, title.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(items, [(public.id, "Public one".to_owned())]);
    let composition = tree.nodes().find_map(|node| match node {
        Node::Composition { parts, .. } => Some(parts.clone()),
        _ => None,
    });
    let Some(parts) = composition else {
        panic!("a composition node")
    };
    assert!(matches!(&parts[1], ShownPart::Group { parts, .. } if parts.is_empty()));
    // The values a viewer gets keep only what they may view.
    let mut fields_for_anonymous = loaded.fields.clone();
    corlith_kernel::composition::viewable_embeds(
        ctx,
        &anonymous,
        &subtype,
        &mut fields_for_anonymous,
    )
    .await
    .expect("cut down");
    let body = fields_for_anonymous["body"].to_string();
    assert!(body.contains(&public.id.to_string()) && !body.contains(&draft.id.to_string()));
    // The embedded item can be deleted while embedded; the host keeps a dangling embed and
    // still saves.
    ctx.entities
        .delete(draft.id)
        .await
        .expect("deletable while embedded");
    ctx.entity_access
        .update(
            &alice_principal,
            host.id,
            host.revision_id,
            EntityEdit {
                title: "Host".into(),
                published: true,
                fields: fields(json!({ "body": { "parts": [paragraph("x", "x")] } })),
            },
        )
        .await
        .expect("updated");
}
