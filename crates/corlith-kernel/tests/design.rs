//! The Page Designer on the server, on every backend: what may be saved over what and by whom,
//! what a draft compiles to, what a page is drawn with, the sheets by name, and the site's
//! styles. That nothing a design keeps back reaches a visitor is proven through HTTP in
//! `corlith-admin/tests/design_withheld.rs`; here, that a private file does not.

use std::net::{IpAddr, Ipv4Addr};

use axum::http::StatusCode;
use corlith_auth::{NewRole, NewUser, Principal, User};
use corlith_core::{Error, Identifier, Settings};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_display::tree::Node;
use corlith_entity::{Entity, FieldDefinition, Subtype};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::design;
use corlith_kernel::design::site::{self, SiteStyles};
use corlith_kernel::governance::{self, Actor, AuditQuery};
use corlith_kernel::language::{self, Direction, Language, LanguageSettings, translation};
use corlith_kernel::media::NewUpload;
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use corlith_media::Visibility;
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

/// A 2×2 PNG, all of one shade (files of one content are one file).
fn png(shade: u8) -> Vec<u8> {
    use std::io::Write;
    let mut raw = Vec::new();
    for _ in 0..2 {
        raw.push(0);
        raw.extend(std::iter::repeat_n(shade, 6));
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

fn fields(value: Value) -> Map<String, Value> {
    let Value::Object(map) = value else {
        panic!("fields must be an object")
    };
    map
}

/// The `feature` type (a designed `body`, one for each language; a `plain` field without a
/// design), French, and three people: Dora designs, Olive designs and may cover the page, Wim
/// writes.
async fn site(ctx: &AppContext) -> [Principal; 3] {
    let mut languages = LanguageSettings::default();
    languages.languages.push(Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    language::save_settings(ctx, &Actor::testing_operator(), languages)
        .await
        .expect("languages");
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("feature"), "Feature")
                .with_field(
                    FieldDefinition::new(name("body"), "Body", name("composition"))
                        .settings(json!({ "design": true, "format": "basic" }))
                        .per_language(true),
                )
                .with_field(FieldDefinition::new(
                    name("plain"),
                    "Plain",
                    name("composition"),
                )),
        )
        .await
        .expect("subtype");
    let write = [
        "content.feature.create",
        "content.feature.edit_any",
        "content.view_published",
        "content.view_unpublished",
        "content.feature.translate_any",
        "language.fr.translate",
        "text.format.basic.use",
        "media.upload",
    ];
    let mut out = Vec::new();
    for (username, more) in [
        ("dora", &["design.use"][..]),
        ("olive", &["design.use", "design.overlay"][..]),
        ("wim", &[][..]),
    ] {
        role(ctx, username, &[&write[..], more].concat()).await;
        let user = user(ctx, username, &[username]).await;
        out.push(principal(ctx, Some(&user)).await);
    }
    out.try_into().expect("three")
}

fn edit(value: &Value) -> EntityEdit {
    EntityEdit {
        title: "A feature".to_owned(),
        published: true,
        fields: fields(json!({ "body": value })),
    }
}

async fn create(ctx: &AppContext, who: &Principal, value: &Value) -> Entity {
    ctx.entity_access
        .create(who, name("content"), name("feature"), edit(value))
        .await
        .expect("created")
}

fn paragraph(id: &str, text: &str) -> Value {
    json!({ "kind": "paragraph", "id": id, "text": [{ "text": text }] })
}

/// One paragraph `p` saying `text`, with `look`.
fn styled(text: &str, look: Value) -> Value {
    json!({
        "parts": [paragraph("p", text)],
        "design": { "version": 1, "parts": { "p": { "styles": { "self": { "base": look } } } } },
    })
}

fn red() -> Value {
    json!({ "text_colour": { "hex": "#aa0000" } })
}

fn refused(result: Result<Entity, Error>) -> bool {
    match result {
        Err(Error::Validation(errors)) => !errors.get("fields.body").is_empty(),
        Err(other) => panic!("{other:?}"),
        Ok(_) => false,
    }
}

async fn save(ctx: &AppContext, who: &Principal, id: Uuid, value: Value) -> Result<Entity, Error> {
    let read = design::read(ctx, who, id, &name("body")).await?;
    design::save(ctx, who, id, &name("body"), read.revision_id, value, None).await
}

async fn get(app: &App, path: &str) -> TestResponse {
    TestClient::new(app.router()).get(path).await
}

// -- saving ---------------------------------------------------------------------------------------

#[corlith_db::test]
async fn a_design_is_read_and_saved_for_those_who_may(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let [dora, _, wim] = site(ctx).await;
    let item = create(ctx, &dora, &styled("One", red())).await;
    let read = design::read(ctx, &dora, item.id, &name("body"))
        .await
        .expect("read");
    assert_eq!(read.value, styled("One", red()));
    assert!(!read.newer && read.may.design && !read.may.overlay);
    // A field without a design, an unknown one, and an item one may not see are all not there.
    for field in ["plain", "nothing"] {
        assert!(matches!(
            design::read(ctx, &dora, item.id, &name(field)).await,
            Err(Error::NotFound(_))
        ));
    }
    let anonymous = principal(ctx, None).await;
    assert!(
        design::read(ctx, &anonymous, item.id, &name("body"))
            .await
            .is_err()
    );
    // Saved over the revision that was read; a second save over it is a conflict.
    let saved = design::save(
        ctx,
        &dora,
        item.id,
        &name("body"),
        read.revision_id,
        styled("Two", red()),
        None,
    )
    .await
    .expect("saved");
    assert_eq!(saved.fields["body"], styled("Two", red()));
    let late = design::save(
        ctx,
        &dora,
        item.id,
        &name("body"),
        read.revision_id,
        styled("Three", red()),
        None,
    )
    .await;
    assert!(matches!(late, Err(Error::Conflict(_))), "{late:?}");
    // A writer changes words, not looks, whichever way it is sent.
    save(ctx, &wim, item.id, styled("Words", red()))
        .await
        .expect("content");
    let blue = styled("Words", json!({ "text_colour": { "hex": "#0000aa" } }));
    assert!(refused(save(ctx, &wim, item.id, blue.clone()).await));
    let now = ctx.entities.get_raw(item.id).await.expect("stored");
    assert!(refused(
        ctx.entity_access
            .update(&wim, item.id, now.revision_id, edit(&blue))
            .await
    ));
    // Nor does he take the design away.
    let bare = json!({ "parts": [paragraph("p", "Words")] });
    assert!(refused(save(ctx, &wim, item.id, bare).await));
}

#[corlith_db::test]
async fn a_design_of_a_newer_corlith_is_never_saved_over(db: Db) {
    let raw = db.clone();
    let app = app(db).await;
    let ctx = app.context();
    let [dora, olive, _] = site(ctx).await;
    let item = create(ctx, &dora, &styled("One", red())).await;
    let newer = json!({
        "parts": [paragraph("p", "One")],
        "design": { "version": 9, "parts": { "p": { "shine": true } } },
    });
    raw.execute(
        &Query::update()
            .table("entities")
            .value("fields", json!({ "body": newer }))
            .and_where(Expr::col("id").eq(item.id))
            .to_owned(),
    )
    .await
    .expect("stored");
    ctx.cache.invalidate_all().await.expect("cleared");
    for value in [
        styled("Two", red()),
        json!({ "parts": [paragraph("p", "Two")] }),
        json!(null),
    ] {
        assert!(
            refused(save(ctx, &olive, item.id, value.clone()).await),
            "{value}"
        );
    }
    // Left out of an ordinary save altogether.
    let now = ctx.entities.get_raw(item.id).await.expect("stored");
    let without = EntityEdit {
        title: "B".to_owned(),
        published: true,
        fields: Map::new(),
    };
    let left_out = ctx
        .entity_access
        .update(&olive, item.id, now.revision_id, without)
        .await;
    assert!(refused(left_out));

    // A visitor is told so and sees nothing of it: half a page would mislead.
    let nobody = principal(ctx, None).await;
    let (node, styles) = drawn(ctx, &nobody, &now).await;
    let node = node.to_string();
    assert!(node.contains("newer version of Corlith"), "{node}");
    assert!(!node.contains("One"), "{node}");
    assert_eq!(styles, Value::Null);
}

#[corlith_db::test]
async fn only_those_who_may_put_a_part_over_the_page(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let [dora, olive, _] = site(ctx).await;
    let item = create(ctx, &dora, &styled("One", red())).await;
    let fixed = |colour: &str| {
        styled(
            "One",
            json!({ "position": "fixed", "text_colour": { "hex": colour } }),
        )
    };
    assert!(refused(save(ctx, &dora, item.id, fixed("#aa0000")).await));
    save(ctx, &olive, item.id, fixed("#aa0000"))
        .await
        .expect("Olive may");
    // What is there already does not stop another change.
    save(ctx, &dora, item.id, fixed("#0000aa"))
        .await
        .expect("a colour");
}

#[corlith_db::test]
async fn a_translation_follows_and_a_writer_does_not_design_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let [dora, _, wim] = site(ctx).await;
    let item = create(ctx, &dora, &styled("One", red())).await;
    let own = styled("Un", json!({ "text_colour": { "hex": "#0000aa" } }));
    let add = |who: Principal, value: Value| async move {
        translation::add(ctx, &who, item.id, "fr", None, edit(&value)).await
    };
    assert!(refused(add(wim.clone(), own).await));
    let following = json!({
        "parts": [paragraph("p", "Un")],
        "design": { "version": 1, "follow": true },
    });
    let french = add(wim, following).await.expect("translated");
    let read = design::read(ctx, &dora, french.id, &name("body"))
        .await
        .expect("read");
    let followed = read.followed.expect("the original's design");
    assert!(followed.part("p").is_some());
    // It is drawn with the original's look.
    let draft = design::compile_draft(ctx, &dora, french.id, &name("body"), &read.value)
        .await
        .expect("compiled");
    assert!(draft.css.contains("#aa0000"), "{}", draft.css);
}

#[corlith_db::test]
async fn a_draft_is_compiled_as_visitors_would_get_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let [dora, _, _] = site(ctx).await;
    let item = create(ctx, &dora, &styled("One", red())).await;
    let field = name("body");
    let draft = design::compile_draft(ctx, &dora, item.id, &field, &styled("x", red()))
        .await
        .expect("compiled");
    let class = &draft.classes["p"]["self"][0];
    assert_eq!(draft.css, format!(".{class}{{color:#aa0000}}"));
    let mut off = styled("x", red());
    off["design"]["off"] = json!(true);
    for value in [off, json!({ "parts": [] })] {
        let draft = design::compile_draft(ctx, &dora, item.id, &field, &value)
            .await
            .expect("compiled");
        assert_eq!(draft.css, "");
    }
    let bad = styled("x", json!({ "text_colour": { "hex": "red;}" } }));
    assert!(
        design::compile_draft(ctx, &dora, item.id, &field, &bad)
            .await
            .is_err()
    );
    let anonymous = principal(ctx, None).await;
    assert!(
        design::compile_draft(ctx, &anonymous, item.id, &field, &off_value())
            .await
            .is_err()
    );
}

fn off_value() -> Value {
    json!({ "parts": [] })
}

// -- what a page is drawn with --------------------------------------------------------------------

/// The composition node of `item` as `who` sees it, and the page's `page_styles`.
async fn drawn(ctx: &AppContext, who: &Principal, item: &Entity) -> (Value, Value) {
    let subtype = ctx
        .subtypes
        .get(&item.entity_type, &item.subtype)
        .await
        .expect("subtype");
    let loaded = ctx
        .entity_access
        .viewable(who, item.id)
        .await
        .expect("viewed");
    let shown = corlith_kernel::presented::present(ctx, who, &loaded, &subtype, "full")
        .await
        .expect("presented");
    let node = shown
        .tree
        .nodes()
        .find(|node| matches!(node, Node::Composition { .. }))
        .map(|node| serde_json::to_value(node).expect("json"))
        .expect("a composition");
    let props = Map::from_iter([(
        "display".to_owned(),
        serde_json::to_value(&shown.tree).expect("json"),
    )]);
    let styles = design::serve::page_styles(&props).unwrap_or(Value::Null);
    (node, styles)
}

#[corlith_db::test]
async fn a_page_gets_class_names_and_sheets_and_no_design(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let [dora, _, _] = site(ctx).await;
    let linked = create(ctx, &dora, &json!({ "parts": [paragraph("p", "Linked")] })).await;
    let mut value = styled("One", red());
    value["design"]["page"] = json!({ "frame": "blank", "hide_title": true });
    value["design"]["parts"]["p"]["name"] = json!("an inside name");
    value["design"]["parts"]["p"]["anchor"] = json!("here");
    value["parts"].as_array_mut().expect("parts").extend([
        json!({ "kind": "button", "id": "b", "text": "Go",
            "link": { "item": { "entity_type": "content", "id": linked.id }, "new_tab": true } }),
        json!({ "kind": "tabs", "id": "t", "label": "Tabs", "items": [
            { "id": "i", "title": "First", "parts": [
                { "kind": "embed", "id": "e", "entity_type": "content", "item": linked.id } ] } ] }),
        json!({ "kind": "search", "id": "live" }),
    ]);
    let item = create(ctx, &dora, &value).await;
    let anonymous = principal(ctx, None).await;
    let (node, styles) = drawn(ctx, &anonymous, &item).await;
    let parts = node["parts"].as_array().expect("parts");
    assert_eq!(parts.len(), 4, "{node}");
    // A live kind is filled in for the visitor.
    assert_eq!(parts[3], json!({ "part": "search", "action": "/search" }));
    assert_eq!(parts[0]["runs"], json!([{ "text": "One" }]));
    assert_eq!(parts[0]["look"]["anchor"], "here");
    let class = parts[0]["look"]["class"].as_str().expect("a class");
    assert_eq!(
        parts[1]["link"],
        json!({ "href": format!("/content/{}", linked.id), "new_tab": true })
    );
    assert_eq!(parts[2]["items"][0]["title"], "First");
    assert_eq!(
        parts[2]["items"][0]["parts"][0]["node"]["title"],
        "A feature"
    );
    let text = node.to_string();
    for never in [
        "an inside name",
        "\"design\"",
        "\"id\":\"p\"",
        "conditions",
        "#aa0000",
    ] {
        assert!(!text.contains(never), "{never}: {text}");
    }
    assert_eq!(styles["frame"], "blank");
    assert_eq!(styles["hide_title"], true);
    let sheets = styles["sheets"].as_array().expect("sheets");
    assert_eq!(sheets.len(), 2);
    assert!(
        sheets[0]
            .as_str()
            .expect("site")
            .starts_with("/design-styles/site/")
    );
    let own = sheets[1].as_str().expect("own");
    assert!(own.starts_with(&format!("/design-styles/{}/", item.revision_id)));
    // An item the visitor may not view is neither linked nor embedded.
    ctx.entity_access
        .update(
            &dora,
            linked.id,
            linked.revision_id,
            EntityEdit {
                published: false,
                ..edit(&json!({ "parts": [paragraph("p", "Linked")] }))
            },
        )
        .await
        .expect("unpublished");
    let (node, _) = drawn(ctx, &anonymous, &item).await;
    assert!(!node.to_string().contains(&linked.id.to_string()), "{node}");

    // The sheet, and again after everything cached is gone.
    for _ in 0..2 {
        let sheet = get(&app, own).await;
        assert_eq!(sheet.status, StatusCode::OK);
        assert_eq!(sheet.text(), format!(".{class}{{color:#aa0000}}"));
        assert_eq!(
            sheet.header("cache-control"),
            Some("public, max-age=31536000, immutable")
        );
        assert_eq!(sheet.header("x-content-type-options"), Some("nosniff"));
        assert_eq!(sheet.header("set-cookie"), None);
        ctx.cache.invalidate_all().await.expect("emptied");
    }
    let site = get(&app, sheets[0].as_str().expect("site")).await;
    assert_eq!(site.status, StatusCode::OK);
    assert!(site.text().contains("--corlith-size-m:1rem"));
}

#[corlith_db::test]
async fn a_wrong_name_and_an_unknown_revision_are_one_404(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let [dora, _, _] = site(ctx).await;
    let item = create(ctx, &dora, &styled("One", red())).await;
    // Another revision, no longer the published one.
    save(
        ctx,
        &dora,
        item.id,
        styled("Two", json!({ "opacity": 500 })),
    )
    .await
    .expect("saved");
    let draft = ctx
        .entity_access
        .create(
            &dora,
            name("content"),
            name("feature"),
            EntityEdit {
                published: false,
                ..edit(&styled("Draft", red()))
            },
        )
        .await
        .expect("a draft");
    let plain = create(ctx, &dora, &json!({ "parts": [paragraph("p", "x")] })).await;
    let mut answers = Vec::new();
    for path in [
        format!("/design-styles/{}/0000000000000000.css", Uuid::now_v7()),
        format!("/design-styles/{}/0000000000000000.css", item.revision_id),
        format!("/design-styles/{}/0000000000000000.css", draft.revision_id),
        format!("/design-styles/{}/0000000000000000.css", plain.revision_id),
        format!("/design-styles/{}/x.css", item.revision_id),
        "/design-styles/nonsense/0000000000000000.css".to_owned(),
        "/design-styles/draft/00000000000000000000000000000000.css".to_owned(),
        "/design-styles/site/x.css".to_owned(),
    ] {
        let answer = get(&app, &path).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{path}");
        let headers: Vec<(String, String)> = answer
            .headers
            .iter()
            .filter(|(name, _)| name.as_str() != "x-request-id")
            .map(|(name, value)| (name.to_string(), format!("{value:?}")))
            .collect();
        answers.push((answer.text(), headers));
    }
    for answer in &answers {
        assert_eq!(answer, &answers[0], "all alike");
    }
    // An old name of the published revision (kept by an outside cache over an update) gets the
    // sheet there is now, not to be kept.
    let now = ctx.entities.get_raw(item.id).await.expect("stored");
    let old = get(
        &app,
        &format!("/design-styles/{}/0000000000000000.css", now.revision_id),
    )
    .await;
    assert_eq!(old.status, StatusCode::OK);
    assert_eq!(old.header("cache-control"), Some("no-cache"));
    assert!(old.text().contains("opacity:0.5"), "{}", old.text());
}

/// A private file shown only in a part with a condition is not to be had through the page.
#[corlith_db::test]
async fn a_private_file_in_a_part_kept_back_stays_private(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let [dora, _, _] = site(ctx).await;
    let mut files = Vec::new();
    for shade in [10, 20, 30] {
        files.push(
            ctx.media
                .upload(
                    ctx,
                    &dora,
                    &Actor::principal(&dora),
                    Some(CLIENT),
                    NewUpload {
                        filename: "dot.png".to_owned(),
                        declared_type: Some("image/png".to_owned()),
                        visibility: Visibility::Private,
                    },
                    &png(shade)[..],
                )
                .await
                .expect("uploaded"),
        );
    }
    let picture =
        |id: &str, file: Uuid| json!({ "kind": "image", "id": id, "file": file, "alt": "A dot" });
    let value = json!({
        "parts": [picture("open", files[0].id), picture("kept", files[1].id)],
        "design": { "version": 1, "parts": {
            "open": { "styles": { "self": { "base": { "background": [{ "picture": { "file": files[2].id } }] } } } },
            "kept": { "conditions": { "signed_in": true } },
        } },
    });
    let item = create(ctx, &dora, &value).await;
    let anonymous = principal(ctx, None).await;
    let mut seen = Vec::new();
    for file in &files {
        seen.push(
            ctx.media
                .may_view(ctx, &anonymous, file)
                .await
                .expect("decided"),
        );
    }
    assert_eq!(seen, [true, false, true]);
    // The page describes the picture behind a part, and not the file kept back.
    let subtype = ctx
        .subtypes
        .get(&item.entity_type, &item.subtype)
        .await
        .expect("subtype");
    let shown = corlith_kernel::presented::present(ctx, &anonymous, &item, &subtype, "full")
        .await
        .expect("presented");
    let described: Vec<bool> = files
        .iter()
        .map(|file| shown.media.files.contains_key(&file.id.to_string()))
        .collect();
    assert_eq!(described, [true, false, true]);
}

// -- the site's styles ----------------------------------------------------------------------------

fn styles(value: Value) -> SiteStyles {
    serde_json::from_value(value).expect("site styles")
}

#[corlith_db::test]
async fn site_styles_are_checked_audited_and_served(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let [dora, olive, _] = site(ctx).await;
    let wanted = || {
        styles(json!({
            "version": 1,
            "colours": [{ "name": "brand", "title": "Brand", "colour": { "hex": "#123456" } }],
            "elements": { "text": { "base": { "text_colour": { "site": "brand" } } } },
            "devices": [{ "name": "phone", "max": 500 }],
        }))
    };
    // Designing pages is not designing the site.
    let denied = site::save(
        ctx,
        &Actor::principal(&olive),
        SiteStyles::default(),
        wanted(),
    )
    .await;
    assert!(matches!(denied, Err(Error::AccessDenied(_))), "{denied:?}");
    let operator = Actor::testing_operator();
    // A family the theme does not bring, and a value that is none.
    for bad in [
        json!({ "version": 1, "fonts": [{ "name": "a", "title": "A", "family": "Elsewhere" }] }),
        json!({ "version": 1, "colours": [{ "name": "a", "title": "A", "colour": { "hex": "#fff;}" } }] }),
    ] {
        assert!(matches!(
            site::save(ctx, &operator, SiteStyles::default(), styles(bad)).await,
            Err(Error::Validation(_))
        ));
    }
    let item = create(
        ctx,
        &dora,
        &json!({
            "parts": [paragraph("p", "One")],
            "design": { "version": 1, "parts": { "p": { "styles": { "self": { "at": { "phone": red() } } } } } },
        }),
    )
    .await;
    let anonymous = principal(ctx, None).await;
    let (_, before) = drawn(ctx, &anonymous, &item).await;
    site::save(ctx, &operator, SiteStyles::default(), wanted())
        .await
        .expect("saved");
    // Made from what is not there any more: nothing is written over the change between.
    let late = site::save(ctx, &operator, SiteStyles::default(), SiteStyles::default()).await;
    assert!(matches!(late, Err(Error::Conflict(_))), "{late:?}");
    assert_eq!(site::styles(ctx).await, wanted());
    let records = governance::audit_log(
        ctx,
        &AuditQuery {
            action: Some("design.site.update".to_owned()),
            source: None,
            search: None,
            limit: 10,
            offset: 0,
        },
    )
    .await
    .expect("audit");
    assert_eq!(records.entries.len(), 1);
    let (node, after) = drawn(ctx, &anonymous, &item).await;
    // A new sheet for the site and, a device having moved, for the page.
    assert_ne!(before["sheets"][0], after["sheets"][0]);
    assert_ne!(before["sheets"][1], after["sheets"][1]);
    let site = get(&app, after["sheets"][0].as_str().expect("site")).await;
    assert!(site.text().contains("--corlith-colour-brand:#123456"));
    let own = get(&app, after["sheets"][1].as_str().expect("own")).await;
    assert!(own.text().contains("max-width:500px"), "{}", own.text());
    let class = node["parts"][0]["look"]["class"].as_str().expect("class");
    assert!(class.starts_with("s-element-text d-"), "{class}");
}

#[corlith_db::test]
async fn the_sites_button_to_the_top_is_on_pages_without_a_design_too(db: Db) {
    use corlith_kernel::paths::{LayoutPage, layout};
    let app = app(db).await;
    let ctx = app.context();
    let [dora, _, _] = site(ctx).await;
    let anonymous = principal(ctx, None).await;
    let button = async || {
        layout(ctx, &anonymous, LayoutPage::Home)
            .await
            .expect("a layout")
            .get("to_top")
            .cloned()
    };
    // Asked first, so that what is kept for visitors must be made anew.
    assert_eq!(button().await, None);
    let wanted = styles(json!({ "version": 1, "to_top": "words" }));
    site::save(
        ctx,
        &Actor::testing_operator(),
        SiteStyles::default(),
        wanted,
    )
    .await
    .expect("saved");
    assert_eq!(button().await, Some(json!("words")));
    // A page's own design says otherwise, and names what else it asks for.
    let mut value = styled("One", red());
    value["design"]["page"] = json!({ "to_top": "none", "snaps": true, "dots": true });
    let item = create(ctx, &dora, &value).await;
    let (_, sent) = drawn(ctx, &anonymous, &item).await;
    assert_eq!(sent["to_top"], "none");
    assert_eq!(sent["snaps"], true);
    assert_eq!(sent["dots"], true);
}

/// Proof for what lies over the page: whoever may not put anything there may not say anything
/// there either. Before, the words and the link of a bar somebody permitted had placed could be
/// made a false sign-in by anybody who edits the page.
#[corlith_db::test]
async fn the_words_and_links_of_what_lies_over_the_page_need_the_permission(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let [dora, olive, wim] = site(ctx).await;
    // A bar with a button in it, and words beside it.
    let page = |button: &str, link: &str, beside: &str, colour: &str| {
        json!({
            "parts": [
                { "kind": "box", "id": "bar", "parts": [
                    { "kind": "button", "id": "go", "text": button, "link": { "path": link } },
                ] },
                paragraph("p", beside),
            ],
            "design": { "version": 1, "parts": { "bar": { "styles": { "self": { "base": {
                "position": "fixed", "text_colour": { "hex": colour },
            } } } } } },
        })
    };
    let placed = page("Book", "/book", "Bread", "#aa0000");
    let item = create(ctx, &olive, &placed).await;
    let mut more = placed.clone();
    more["parts"][0]["parts"]
        .as_array_mut()
        .expect("parts")
        .push(paragraph("new", "Log in here"));
    let mut moved = placed.clone();
    let words = moved["parts"][1].take();
    moved["parts"] = json!([{ "kind": "box", "id": "bar", "parts": [words] }]);
    for who in [&dora, &wim] {
        for value in [
            page("Log in", "/book", "Bread", "#aa0000"),
            page("Book", "/elsewhere", "Bread", "#aa0000"),
            more.clone(),
            moved.clone(),
        ] {
            assert!(
                refused(save(ctx, who, item.id, value.clone()).await),
                "{value}"
            );
        }
        // Beside it everything is as it was.
        save(ctx, who, item.id, page("Book", "/book", "Rolls", "#aa0000"))
            .await
            .expect("words beside it");
        save(ctx, who, item.id, placed.clone())
            .await
            .expect("and back");
    }
    save(
        ctx,
        &dora,
        item.id,
        page("Book", "/book", "Bread", "#0000aa"),
    )
    .await
    .expect("its colour");
    save(
        ctx,
        &olive,
        item.id,
        page("Reserve", "/reserve", "Bread", "#0000aa"),
    )
    .await
    .expect("Olive may");
    // Taken off the page altogether.
    save(ctx, &dora, item.id, styled("Bread", red()))
        .await
        .expect("less is no overlay");
}

/// The same in translations, which are drawn with the original's design: a new one, a saved one,
/// a draft of one, and one that comes to follow the design with other words in it already.
#[corlith_db::test]
async fn a_translation_says_over_the_page_what_somebody_permitted_let_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let [dora, olive, wim] = site(ctx).await;
    let parts = |button: &str, link: &str, beside: &str| {
        json!([
            { "kind": "box", "id": "bar", "parts": [
                { "kind": "button", "id": "go", "text": button, "link": { "path": link } },
            ] },
            paragraph("p", beside),
        ])
    };
    let follow = json!({ "version": 1, "follow": true });
    let french = |button: &str, link: &str, beside: &str| json!({ "parts": parts(button, link, beside), "design": follow });
    let own = json!({ "version": 1, "parts": { "bar": { "styles": { "self": { "base": { "position": "fixed" } } } } } });
    let page = json!({ "parts": parts("Book", "/book", "Bread"), "design": own });
    let item = create(ctx, &olive, &page).await;
    let add = |who: Principal, language: &'static str, value: Value| async move {
        translation::add(ctx, &who, item.id, language, None, edit(&value)).await
    };
    // A new one.
    for value in [
        french("Connexion", "/book", "Pain"),
        french("Book", "/elsewhere", "Pain"),
    ] {
        assert!(
            refused(add(wim.clone(), "fr", value.clone()).await),
            "{value}"
        );
    }
    let added = add(wim.clone(), "fr", french("Book", "/book", "Pain"))
        .await
        .expect("the original's words over the page, its own beside it");
    let field = name("body");
    let store = async |who: &Principal, value: Value| {
        let stored = ctx.entities.get_raw(added.id).await.expect("stored");
        let edited = design::read(ctx, who, added.id, &field)
            .await
            .expect("read");
        let draft = edited.check(who, &field, &value);
        let saved = translation::save(
            ctx,
            who,
            added.id,
            stored.latest_revision_id(),
            edit(&value),
            false,
        )
        .await;
        assert_eq!(
            draft.is_err(),
            saved.is_err(),
            "a draft is held to what a save is: {value}"
        );
        saved
    };
    // A saved one.
    for who in [&wim, &dora] {
        assert!(refused(
            store(who, french("Connexion", "/book", "Pain")).await
        ));
        assert!(refused(
            store(who, french("Book", "/elsewhere", "Pain")).await
        ));
        store(who, french("Book", "/book", "Brioche"))
            .await
            .expect("beside it");
        store(who, french("Book", "/book", "Pain"))
            .await
            .expect("and back");
    }
    // Olive translates the bar; what she wrote stays when others save, and can be taken away.
    let hers = french("Reserver", "/reserver", "Pain");
    store(&olive, hers.clone()).await.expect("Olive may");
    let mut beside = hers;
    beside["parts"][1] = paragraph("p", "Brioche");
    store(&wim, beside).await.expect("hers is kept");
    assert!(refused(
        store(&wim, french("Connexion", "/reserver", "Pain")).await
    ));
    store(&wim, french("Book", "/book", "Pain"))
        .await
        .expect("the original's words");
    store(
        &dora,
        json!({ "parts": [paragraph("p", "Pain")], "design": follow }),
    )
    .await
    .expect("no bar at all");
    assert!(refused(
        store(&dora, french("Connexion", "/book", "Pain")).await
    ));
    // With a design of its own nothing is over the page; following again puts the words there.
    let plain = json!({ "parts": parts("Connexion", "/elsewhere", "Pain"), "design": { "version": 1, "parts": {} } });
    store(&dora, plain)
        .await
        .expect("nothing lies over the page");
    assert!(refused(
        store(&dora, french("Connexion", "/elsewhere", "Pain")).await
    ));
}

/// Proof for imported styles: a font family must be one the site's theme brings, whichever way
/// the styles come in.
#[corlith_db::test]
async fn imported_site_styles_name_only_fonts_of_the_theme(db: Db) {
    use corlith_kernel::config_transfer::{Documents, export_documents};
    let app = app(db).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    let import = async |family: &str| {
        let mut all = export_documents(ctx, &operator).await.expect("export");
        all.insert(
            site::SITE_DOCUMENT.to_owned(),
            json!({ "version": 1, "fonts": [{ "name": "a", "title": "A", "family": family }] }),
        );
        let dir = tempfile::tempdir().expect("dir");
        for (document, value) in &all {
            std::fs::write(
                dir.path().join(format!("{document}.yml")),
                serde_yaml_ng::to_string(value).expect("yaml"),
            )
            .expect("written");
        }
        let documents = Documents::from_dir(dir.path()).expect("documents");
        governance::import_config(ctx, &operator, documents, false).await
    };
    let refused = import("Elsewhere").await;
    assert!(matches!(refused, Err(Error::Validation(_))), "{refused:?}");
    assert_eq!(site::styles(ctx).await, SiteStyles::default());
    // One kept from another theme stays, as when it is saved.
    let kept =
        styles(json!({ "version": 1, "fonts": [{ "name": "a", "title": "A", "family": "Kept" }] }));
    ctx.config
        .set_as(site::SITE_DOCUMENT, &kept)
        .await
        .expect("stored");
    import("Kept").await.expect("imports");
}
