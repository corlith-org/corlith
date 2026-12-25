//! Exploit tests for the twelfth security review, kernel side, on every backend. Each test
//! failed against the code the review read (`f9ef052`) and passes with its fix.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::http::{HeaderMap, Method};
use corlith_auth::{NewRole, NewUser, Principal, User, UserStatus};
use corlith_core::{Error, HookBus, Identifier, Settings, handler_fn};
use corlith_db::Db;
use corlith_db::Timestamp;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::FormattedText;
use corlith_entity::{Cardinality, Entity, FieldDefinition, Subtype};
use corlith_kernel::editorial::schedule::{self, Action};
use corlith_kernel::editorial::working::{self, Draft, Subject};
use corlith_kernel::editorial::{PUBLISHING_SCHEDULE, SCHEDULES, WORKING_COPIES};
use corlith_kernel::governance::{self, Actor, AuditQuery, audit_log, in_a_request_for_tests};
use corlith_kernel::media::{MEDIA_UPLOAD, NewUpload};
use corlith_kernel::terms::{self, PARENT_FIELD, POSITION_FIELD, TreeEntry};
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

fn site_settings(settings: &mut Settings) {
    settings.media = serde_json::from_value(json!({
        "upload": { "max_bytes": 64 * 1024, "allowed_types": ["image/png", "text/plain"] },
        "renditions": [{ "name": "thumb", "operations": [{ "op": "scale", "width": 4 }] }],
    }))
    .expect("media settings");
}

async fn app(db: Db) -> App {
    AppBuilder::testing(db)
        .settings(site_settings)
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

const CLIENT: IpAddr = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9));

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

fn refused_on<T: std::fmt::Debug>(result: &Result<T, Error>, field: &str) -> bool {
    matches!(result, Err(Error::Validation(errors)) if !errors.get(field).is_empty())
}

/// `story`: an image, a composition, formatted text and a plain `secret`.
async fn stories(ctx: &AppContext) -> Subtype {
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("story"), "Story")
                .with_field(FieldDefinition::new(name("image"), "Image", name("image")))
                .with_field(FieldDefinition::new(
                    name("body"),
                    "Body",
                    name("composition"),
                ))
                .with_field(FieldDefinition::new(
                    name("note"),
                    "Note",
                    name("formatted_text"),
                ))
                .with_field(FieldDefinition::new(name("secret"), "Secret", name("text"))),
        )
        .await
        .expect("subtype")
}

/// An editor of stories who may upload and write basic text: what the content editor needs.
async fn writer(ctx: &AppContext, username: &str) -> Principal {
    if ctx.roles.get("writer").await.is_err() {
        role(
            ctx,
            "writer",
            &[
                "content.story.create",
                "content.story.edit_any",
                "content.view_published",
                "content.view_unpublished",
                "text.format.basic.use",
                "text.format.plain.use",
                MEDIA_UPLOAD,
                PUBLISHING_SCHEDULE,
            ],
        )
        .await;
    }
    principal(ctx, Some(&user(ctx, username, &["writer"]).await)).await
}

async fn administrator(ctx: &AppContext, username: &str) -> Principal {
    principal(ctx, Some(&user(ctx, username, &["administrator"]).await)).await
}

/// `secret` (and `image`) hidden from everyone but administrators (field access).
fn hide(ctx: &AppContext, hidden: &'static [&'static str]) {
    ctx.hooks.register(
        "entity.content.view_fields",
        "probe",
        0,
        handler_fn(move |payload: Value| async move {
            Ok(if payload["context"]["admin"] == json!(true) {
                json!({ "hidden": [] })
            } else {
                json!({ "hidden": hidden })
            })
        }),
    );
}

fn new_story() -> Subject {
    Subject::New {
        entity_type: name("content"),
        subtype: name("story"),
    }
}

fn draft(value: Value) -> Draft {
    Draft {
        title: "Draft".to_owned(),
        published: false,
        fields: fields(value),
    }
}

fn image_part(file: Uuid) -> Value {
    json!({ "parts": [{ "kind": "image", "id": "i", "file": file, "alt": "A picture" }] })
}

/// A working copy written straight into the table (as an older version, or a lost check,
/// could have left it): what restore and preview must still refuse to show.
async fn insert_copy(ctx: &AppContext, who: &Principal, subject_key: &str, data: Value) {
    let now = Timestamp::now();
    ctx.db
        .execute(
            &Query::insert()
                .into_table(WORKING_COPIES)
                .columns([
                    "id",
                    "account_id",
                    "subject",
                    "entity_type",
                    "subtype",
                    "entity_id",
                    "base_revision",
                    "entry_form",
                    "data",
                    "bytes",
                    "created_at",
                    "updated_at",
                ])
                .values([
                    Uuid::now_v7().into(),
                    who.user_id().expect("account").into(),
                    subject_key.into(),
                    "content".into(),
                    "story".into(),
                    Option::<Uuid>::None.into(),
                    Option::<Uuid>::None.into(),
                    "default".into(),
                    data.into(),
                    1_i64.into(),
                    now.into(),
                    now.into(),
                ])
                .expect("values")
                .to_owned(),
        )
        .await
        .expect("inserted");
}

// -- C1 -------------------------------------------------------------------------------------

/// C1: a working copy was checked only by the field types' own rules, never by the save-time
/// author rules (the media writer rule, the text format permission, the composition checks);
/// the live preview then described any file a copy named and signed its rendition URLs —
/// another account's private image included.
#[corlith_db::test]
async fn c1_a_working_copy_passes_the_same_author_checks_as_a_save(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let subtype = stories(ctx).await;
    let owner = writer(ctx, "owner").await;
    let author = writer(ctx, "author").await;
    let private = upload(ctx, &owner, Visibility::Private).await;
    let own = upload(ctx, &author, Visibility::Private).await;

    // Another account's private image, as an image field or a composition part: refused.
    for value in [
        json!({ "image": { "file_id": private.id, "alt": "A picture" } }),
        json!({ "body": image_part(private.id) }),
    ] {
        let saved = working::save(
            ctx,
            &author,
            &new_story(),
            "default",
            None,
            None,
            draft(value),
        )
        .await;
        assert!(
            matches!(&saved, Err(Error::Validation(_))),
            "C1: a draft newly referenced a file its author may not use: {saved:?}"
        );
    }
    // Text in a format its author may not use: refused, as a save is.
    let saved = working::save(
        ctx,
        &author,
        &new_story(),
        "default",
        None,
        None,
        draft(json!({ "note": { "value": "<p>rich</p>", "format": "rich" } })),
    )
    .await;
    assert!(
        refused_on(&saved, "fields.note"),
        "C1: a draft in a format its author may not use was stored: {saved:?}"
    );
    // The author's own upload is fine, and an incomplete draft still is.
    working::save(
        ctx,
        &author,
        &new_story(),
        "default",
        None,
        None,
        Draft {
            title: String::new(),
            published: false,
            fields: fields(json!({ "image": { "file_id": own.id, "alt": "A picture" } })),
        },
    )
    .await
    .expect("the author's own file in an untitled draft");

    // A copy that names the private file anyway (written straight into the table) is neither
    // restored into the form nor previewed with it.
    working::discard(ctx, &author, &new_story())
        .await
        .expect("discarded");
    insert_copy(
        ctx,
        &author,
        "new:content.story",
        json!({
            "title": "Smuggled",
            "published": false,
            "fields": {
                "image": { "file_id": private.id, "alt": "A picture" },
                "body": image_part(private.id),
                "secret": "kept",
            },
        }),
    )
    .await;
    let restored = working::find(ctx, &author, &new_story())
        .await
        .expect("found")
        .expect("a copy without the refused values");
    assert!(
        !restored.draft.fields.contains_key("image") && !restored.draft.fields.contains_key("body"),
        "C1: a stored copy brought back a file its author may not use: {:?}",
        restored.draft.fields
    );
    assert_eq!(restored.draft.fields["secret"], json!("kept"));
    let (item, _) = working::preview_item(ctx, &author, &new_story())
        .await
        .expect("preview");
    assert!(
        !item.fields.contains_key("image") && !item.fields.contains_key("body"),
        "C1: the preview showed a file its author may not use"
    );
    // Defence in depth: a page's media prop for a preview keeps no file its author may not see.
    let mut files = Map::new();
    files.insert(private.id.to_string(), json!({ "id": private.id }));
    files.insert(own.id.to_string(), json!({ "id": own.id }));
    let kept = ctx
        .media
        .previewable(ctx, &author, &subtype, None, files)
        .await
        .expect("held");
    assert!(
        !kept.contains_key(&private.id.to_string()),
        "C1: the preview would describe and sign another account's private file"
    );
    assert!(kept.contains_key(&own.id.to_string()));
}

// -- C2 -------------------------------------------------------------------------------------

/// C2: a multi-valued `composition` field skipped every kernel check (the format permission,
/// the format's links, and that the author may view a newly embedded item), and its values
/// kept unviewable embeds in page and API props.
#[corlith_db::test]
async fn c2_every_item_of_a_multi_valued_composition_gets_the_author_checks(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let subtype = ctx
        .entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("leaflet"), "Leaflet").with_field(
                FieldDefinition::new(name("body"), "Body", name("composition"))
                    .cardinality(Cardinality::Unlimited)
                    .settings(json!({ "format": "rich" })),
            ),
        )
        .await
        .expect("subtype");
    let owner = writer(ctx, "owner").await;
    let hidden = ctx
        .entity_access
        .create(
            &owner,
            name("content"),
            name("story"),
            edit("Hidden draft", false, json!({})),
        )
        .await
        .expect("an unpublished story");
    // May write leaflets in the field's (restricted) format, may view published items only.
    role(
        ctx,
        "pager",
        &[
            "content.leaflet.create",
            "content.leaflet.edit_own",
            "content.view_published",
            "text.format.rich.use",
        ],
    )
    .await;
    let author = principal(ctx, Some(&user(ctx, "pager", &["pager"]).await)).await;
    let embed = |item: Uuid| json!({ "parts": [{ "kind": "embed", "id": "e", "entity_type": "content", "item": item }] });
    let paragraph =
        json!({ "parts": [{ "kind": "paragraph", "id": "p", "text": [{ "text": "Hi" }] }] });
    let created = ctx
        .entity_access
        .create(
            &author,
            name("content"),
            name("leaflet"),
            edit(
                "Page",
                true,
                json!({ "body": [paragraph.clone(), embed(hidden.id)] }),
            ),
        )
        .await;
    assert!(
        matches!(&created, Err(Error::Validation(errors))
            if errors.get("fields.body").iter().any(|m| m == "must reference an existing `content` entity")),
        "C2: an unviewable item was embedded through a list value: {created:?}"
    );
    // Without the field's format permission, no item may be written either.
    role(
        ctx,
        "pager_no_format",
        &["content.leaflet.create", "content.view_published"],
    )
    .await;
    let unformatted = principal(ctx, Some(&user(ctx, "plain", &["pager_no_format"]).await)).await;
    let created = ctx
        .entity_access
        .create(
            &unformatted,
            name("content"),
            name("leaflet"),
            edit("Page", true, json!({ "body": [paragraph.clone()] })),
        )
        .await;
    assert!(
        refused_on(&created, "fields.body"),
        "C2: a composition list was written without the format permission: {created:?}"
    );
    // A valid list is fine, and an item kept as stored needs nothing more.
    let page = ctx
        .entity_access
        .create(
            &author,
            name("content"),
            name("leaflet"),
            edit("Page", true, json!({ "body": [paragraph.clone()] })),
        )
        .await
        .expect("a page");
    // Values shown keep only the embeds the viewer may view, in every item.
    let mut shown = fields(json!({ "body": [paragraph.clone(), embed(hidden.id)] }));
    let anonymous = principal(ctx, None).await;
    corlith_kernel::composition::viewable_embeds(ctx, &anonymous, &subtype, &mut shown)
        .await
        .expect("cut");
    assert!(
        !shown.to_string_lossy().contains(&hidden.id.to_string()),
        "C2: an unviewable embed stayed in a list value's props: {shown:?}"
    );
    assert_eq!(page.fields["body"][0], paragraph);
}

trait Lossy {
    fn to_string_lossy(&self) -> String;
}

impl Lossy for Map<String, Value> {
    fn to_string_lossy(&self) -> String {
        Value::Object(self.clone()).to_string()
    }
}

// -- C3 -------------------------------------------------------------------------------------

/// C3: a revert copied the old revision's fields wholesale: an editor who may not see a field
/// rolled it back blind.
#[corlith_db::test]
async fn c3_a_revert_keeps_the_fields_hidden_from_the_reverter(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    hide(ctx, &["secret"]);
    let admin = administrator(ctx, "root").await;
    let editor = writer(ctx, "editor").await;
    let first = ctx
        .entity_access
        .create(
            &admin,
            name("content"),
            name("story"),
            edit("First", true, json!({ "secret": "A" })),
        )
        .await
        .expect("story");
    let second = ctx
        .entity_access
        .update(
            &admin,
            first.id,
            first.revision_id,
            edit("Second", true, json!({ "secret": "C" })),
        )
        .await
        .expect("updated");
    let reverted = ctx
        .entity_access
        .revert(&editor, second.id, first.revision_id)
        .await
        .expect("reverted");
    assert_eq!(
        reverted.title, "First",
        "the visible part of the revert happens"
    );
    assert_eq!(
        ctx.entities.get_raw(first.id).await.expect("stored").fields["secret"],
        json!("C"),
        "C3: a revert rolled back a field hidden from the reverter"
    );
    // A field hidden from them that the old revision lacked is not removed either.
    let bare = ctx
        .entity_access
        .create(
            &admin,
            name("content"),
            name("story"),
            edit("Bare", true, json!({})),
        )
        .await
        .expect("story");
    let filled = ctx
        .entity_access
        .update(
            &admin,
            bare.id,
            bare.revision_id,
            edit("Bare", true, json!({ "secret": "S" })),
        )
        .await
        .expect("updated");
    ctx.entity_access
        .revert(&editor, filled.id, bare.revision_id)
        .await
        .expect("reverted");
    assert_eq!(
        ctx.entities.get_raw(bare.id).await.expect("stored").fields["secret"],
        json!("S"),
        "C3: a revert removed a field hidden from the reverter"
    );
    // An administrator, who sees the field, reverts it.
    ctx.entity_access
        .revert(&admin, first.id, first.revision_id)
        .await
        .expect("reverted");
    assert_eq!(
        ctx.entities.get_raw(first.id).await.expect("stored").fields["secret"],
        json!("A")
    );
}

// -- C4 -------------------------------------------------------------------------------------

/// C4: a private file was served to anyone who could view an item referencing it, whatever
/// field held the reference — a field hidden from them included.
#[corlith_db::test]
async fn c4_a_private_file_in_a_hidden_field_is_not_served_through_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    hide(ctx, &["image"]);
    let admin = administrator(ctx, "root").await;
    let file = upload(ctx, &admin, Visibility::Private).await;
    ctx.entity_access
        .create(
            &admin,
            name("content"),
            name("story"),
            edit(
                "Published",
                true,
                json!({ "image": { "file_id": file.id, "alt": "A picture" } }),
            ),
        )
        .await
        .expect("story");
    let anonymous = principal(ctx, None).await;
    let reader = writer(ctx, "reader").await;
    for (who, label) in [(&anonymous, "anonymous"), (&reader, "a reader")] {
        assert!(
            !ctx.media.may_view(ctx, who, &file).await.expect("decided"),
            "C4: {label} may view a private file through a field hidden from them"
        );
    }
    let served = ctx
        .media
        .serve(
            ctx,
            &anonymous,
            file.id,
            &Method::GET,
            &HeaderMap::new(),
            None,
        )
        .await;
    assert!(
        matches!(served, Err(Error::NotFound(_))),
        "C4: /files/<id> served a file referenced only in a hidden field"
    );
    // A private file in a field the viewer may see stays viewable through it.
    let shown = upload(ctx, &admin, Visibility::Private).await;
    ctx.entity_access
        .create(
            &admin,
            name("content"),
            name("story"),
            edit("Shown", true, json!({ "body": image_part(shown.id) })),
        )
        .await
        .expect("story");
    assert!(
        ctx.media
            .may_view(ctx, &anonymous, &shown)
            .await
            .expect("decided"),
        "a private file in a visible field of a published item stays viewable"
    );
}

// -- C5 -------------------------------------------------------------------------------------

/// C5: a tree save wrote its moves one by one and undid them as the site from a stale
/// snapshot when a later move failed: a concurrent edit made meanwhile was silently reverted,
/// and a crash left a partial tree.
#[corlith_db::test]
async fn c5_a_tree_save_writes_nothing_unless_every_move_is_saved(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    terms::create_set(
        ctx,
        &Actor::testing_operator(),
        name("topics"),
        "Topics",
        "",
    )
    .await
    .expect("term set");
    let admin = administrator(ctx, "root").await;
    let term = |title: &'static str, parent: Option<Uuid>| {
        let admin = admin.clone();
        async move {
            let mut fields = Map::new();
            if let Some(parent) = parent {
                fields.insert(PARENT_FIELD.to_owned(), json!(parent.to_string()));
            }
            ctx.entity_access
                .create(
                    &admin,
                    name("term"),
                    name("topics"),
                    EntityEdit {
                        title: title.to_owned(),
                        published: true,
                        fields,
                    },
                )
                .await
                .expect("term")
        }
    };
    let top = term("Top", None).await;
    let a = term("A", Some(top.id)).await;
    let refuse = term("Refuse", None).await;
    // While the save checks "Refuse", someone else changes A's position (once); then "Refuse"
    // is refused.
    let fired = Arc::new(AtomicBool::new(false));
    let hook_ctx = ctx.clone();
    let hook_admin = admin.clone();
    let hook_fired = Arc::clone(&fired);
    ctx.hooks.register(
        "entity.term.validate",
        "test",
        HookBus::DEFAULT_PRIORITY,
        handler_fn(move |payload: Value| {
            let (ctx, admin, fired) = (
                hook_ctx.clone(),
                hook_admin.clone(),
                Arc::clone(&hook_fired),
            );
            async move {
                if payload["title"] != json!("Refuse") {
                    return Ok(json!({ "errors": {} }));
                }
                if !fired.swap(true, Ordering::SeqCst) {
                    let current = ctx.entities.get_raw(a.id).await?;
                    let mut fields = current.fields.clone();
                    fields.insert(POSITION_FIELD.to_owned(), json!(77));
                    ctx.entity_access
                        .update(
                            &admin,
                            a.id,
                            current.revision_id,
                            EntityEdit {
                                title: current.title.clone(),
                                published: current.status,
                                fields,
                            },
                        )
                        .await?;
                }
                Ok(json!({ "errors": { "title": ["refused"] } }))
            }
        }),
    );
    let revisions_before = ctx
        .entities
        .revisions(top.id)
        .await
        .expect("revisions")
        .len();
    let saved = terms::save_tree(
        ctx,
        &admin,
        &name("topics"),
        &[
            TreeEntry {
                id: top.id,
                parent: None,
                position: 5,
            },
            TreeEntry {
                id: a.id,
                parent: None,
                position: 0,
            },
            TreeEntry {
                id: refuse.id,
                parent: Some(top.id),
                position: 0,
            },
        ],
    )
    .await;
    assert!(saved.is_err());
    assert!(fired.load(Ordering::SeqCst), "the concurrent edit ran");
    let a_now = ctx.entities.get_raw(a.id).await.expect("A");
    assert_eq!(
        a_now.fields[POSITION_FIELD],
        json!(77),
        "C5: the failed save's undo overwrote a concurrent edit"
    );
    assert_eq!(
        a_now.fields.get(PARENT_FIELD),
        Some(&json!(top.id.to_string())),
        "C5: a move of the failed save stayed"
    );
    assert_eq!(
        ctx.entities
            .revisions(top.id)
            .await
            .expect("revisions")
            .len(),
        revisions_before,
        "C5: a failed tree save wrote (and undid) a move: it was not all or nothing"
    );
    assert_eq!(
        ctx.entities
            .get_raw(top.id)
            .await
            .expect("top")
            .fields
            .get(POSITION_FIELD),
        top.fields.get(POSITION_FIELD)
    );
}

// -- C6 -------------------------------------------------------------------------------------

async fn make_due(ctx: &AppContext) {
    ctx.db
        .execute(
            &Query::update()
                .table(SCHEDULES)
                .value(
                    "run_at",
                    Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::minutes(5)),
                )
                .and_where(Expr::col("state").eq("pending"))
                .to_owned(),
        )
        .await
        .expect("due");
}

async fn state_of(ctx: &AppContext, id: Uuid) -> (String, Option<String>) {
    ctx.db
        .fetch_one(
            &Query::select()
                .columns(["state", "outcome"])
                .from(SCHEDULES)
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await
        .expect("schedule")
}

/// The revision of item `id` as its scheduler sees it now (a schedule binds to it).
async fn seen(ctx: &AppContext, id: Uuid) -> Option<Uuid> {
    Some(ctx.entities.get_raw(id).await.expect("item").revision_id)
}

fn soon() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now() + chrono::TimeDelta::hours(1)
}

async fn save_as(ctx: &AppContext, who: &Principal, id: Uuid, title: &str, published: bool) {
    let current = ctx.entities.get_raw(id).await.expect("item");
    ctx.entity_access
        .update(
            who,
            id,
            current.revision_id,
            EntityEdit {
                title: title.to_owned(),
                published,
                fields: current.fields.clone(),
            },
        )
        .await
        .expect("saved");
}

/// C6: a schedule was bound to the item, not to what its scheduler saw: it published whatever
/// the item held when due (someone else's later text), a takedown did not cancel a pending
/// publish, and a run taken over after a lost claim could publish over a takedown.
#[corlith_db::test]
async fn c6_a_publish_schedule_publishes_only_what_its_scheduler_decided(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let alice = writer(ctx, "alice").await;
    let bob = writer(ctx, "bob").await;
    let admin = administrator(ctx, "root").await;
    let actor = Actor::principal(&alice);
    let story = |title: &'static str| {
        let alice = alice.clone();
        async move {
            ctx.entity_access
                .create(
                    &alice,
                    name("content"),
                    name("story"),
                    edit(title, false, json!({})),
                )
                .await
                .expect("story")
        }
    };

    // 1. Someone else changes the item after it was scheduled: not published, skipped.
    let changed = story("Embargoed").await;
    let set = schedule::set(
        ctx,
        &alice,
        &actor,
        &name("content"),
        changed.id,
        Action::Publish,
        Some(soon()),
        seen(ctx, changed.id).await,
    )
    .await
    .expect("set")
    .expect("a schedule");
    save_as(ctx, &bob, changed.id, "Bob's placeholder", false).await;
    make_due(ctx).await;
    schedule::run_due(ctx).await.expect("ran");
    assert!(
        !ctx.entities.get_raw(changed.id).await.expect("item").status,
        "C6: a schedule published content its scheduler never saw"
    );
    assert_eq!(state_of(ctx, set.id).await.0, "skipped");

    // 2. The scheduler's own later edits are theirs to publish.
    let own = story("Own").await;
    let set = schedule::set(
        ctx,
        &alice,
        &actor,
        &name("content"),
        own.id,
        Action::Publish,
        Some(soon()),
        seen(ctx, own.id).await,
    )
    .await
    .expect("set")
    .expect("a schedule");
    let revised = save_as(ctx, &alice, own.id, "Own, revised", false);
    in_a_request_for_tests(&alice, revised).await;
    make_due(ctx).await;
    schedule::run_due(ctx).await.expect("ran");
    assert!(ctx.entities.get_raw(own.id).await.expect("item").status);
    assert_eq!(state_of(ctx, set.id).await.0, "done");

    // 3. A manual unpublish (a takedown) cancels a pending publish, audited.
    let taken = story("Taken down").await;
    save_as(ctx, &alice, taken.id, "Taken down", true).await;
    let set = schedule::set(
        ctx,
        &alice,
        &actor,
        &name("content"),
        taken.id,
        Action::Publish,
        Some(soon()),
        seen(ctx, taken.id).await,
    )
    .await
    .expect("set")
    .expect("a schedule");
    save_as(ctx, &admin, taken.id, "Taken down", false).await;
    let (state, _) = state_of(ctx, set.id).await;
    assert_eq!(
        state, "cancelled",
        "C6: a takedown left a pending publish in place"
    );
    let audit = audit_log(
        ctx,
        &AuditQuery {
            limit: 200,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit");
    let admin_id = admin.user_id().map(|id| id.to_string());
    assert!(
        audit
            .entries
            .iter()
            .any(|entry| entry.action == schedule::SCHEDULE_CANCEL.name()
                && entry.actor_id == admin_id),
        "the cancellation is audited as the account that unpublished"
    );
    make_due(ctx).await;
    schedule::run_due(ctx).await.expect("ran");
    assert!(!ctx.entities.get_raw(taken.id).await.expect("item").status);

    // 4. A run that published and then lost its claim (a crash before `finish`) is taken
    // over after a takedown: it must not publish again.
    let crashed = story("Crashed").await;
    let set = schedule::set(
        ctx,
        &alice,
        &actor,
        &name("content"),
        crashed.id,
        Action::Publish,
        Some(soon()),
        seen(ctx, crashed.id).await,
    )
    .await
    .expect("set")
    .expect("a schedule");
    make_due(ctx).await;
    schedule::run_due(ctx).await.expect("ran");
    assert!(ctx.entities.get_raw(crashed.id).await.expect("item").status);
    save_as(ctx, &admin, crashed.id, "Crashed", false).await;
    // As if the first run had died before recording `done`: still `running`, claim expired.
    ctx.db
        .execute(
            &Query::update()
                .table(SCHEDULES)
                .value("state", "running")
                .value(
                    "claimed_until",
                    Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::minutes(1)),
                )
                .and_where(Expr::col("id").eq(set.id))
                .to_owned(),
        )
        .await
        .expect("crashed");
    schedule::run_due(ctx).await.expect("ran");
    assert!(
        !ctx.entities.get_raw(crashed.id).await.expect("item").status,
        "C6: a taken-over run published over a takedown"
    );
    assert_ne!(state_of(ctx, set.id).await.0, "done");
}

// -- C7 -------------------------------------------------------------------------------------

/// C7: any author could pin any item they may view against deletion by embedding it in a
/// draft of their own.
#[corlith_db::test]
async fn c7_an_embed_does_not_pin_an_item_against_deletion(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let subtype = stories(ctx).await;
    role(
        ctx,
        "owner",
        &[
            "content.story.create",
            "content.story.edit_own",
            "content.story.delete_own",
            "content.view_published",
            "text.format.basic.use",
        ],
    )
    .await;
    let alice = principal(ctx, Some(&user(ctx, "alice", &["owner"]).await)).await;
    let bob = principal(ctx, Some(&user(ctx, "bob", &["owner"]).await)).await;
    let page = ctx
        .entity_access
        .create(
            &alice,
            name("content"),
            name("story"),
            edit("Alice's page", true, json!({})),
        )
        .await
        .expect("page");
    let embed = |item: Uuid| json!({ "parts": [{ "kind": "embed", "id": "e", "entity_type": "content", "item": item }] });
    let pin = ctx
        .entity_access
        .create(
            &bob,
            name("content"),
            name("story"),
            edit("Bob's draft", false, json!({ "body": embed(page.id) })),
        )
        .await
        .expect("Bob embeds Alice's page");
    let deleted = ctx.entity_access.delete(&alice, page.id).await;
    assert!(
        deleted.is_ok(),
        "C7: an embed in someone else's draft pinned the page against deletion: {deleted:?}"
    );
    // Bob's draft keeps its (now dangling) embed, saves as before, and shows nothing for it.
    ctx.entity_access
        .update(
            &bob,
            pin.id,
            pin.revision_id,
            edit(
                "Bob's draft, edited",
                false,
                json!({ "body": embed(page.id) }),
            ),
        )
        .await
        .expect("a dangling embed kept as stored does not block a save");
    let mut shown = ctx.entities.get_raw(pin.id).await.expect("draft").fields;
    corlith_kernel::composition::viewable_embeds(ctx, &bob, &subtype, &mut shown)
        .await
        .expect("cut");
    assert!(
        !Value::Object(shown)
            .to_string()
            .contains(&page.id.to_string())
    );
    // Embedding a missing item anew is still refused.
    let other = ctx
        .entity_access
        .create(
            &bob,
            name("content"),
            name("story"),
            edit("Other", false, json!({})),
        )
        .await
        .expect("story");
    let refused = ctx
        .entity_access
        .update(
            &bob,
            other.id,
            other.revision_id,
            edit("Other", false, json!({ "body": embed(page.id) })),
        )
        .await;
    assert!(refused_on(&refused, "fields.body"));
}

// -- C8, C10 --------------------------------------------------------------------------------

/// C8: previews filled the shared, unbounded render cache with every keystroke's text.
#[corlith_db::test]
async fn c8_a_preview_renders_text_without_the_shared_cache(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let text: FormattedText =
        serde_json::from_value(json!({ "value": "<p>Unsaved draft</p>", "format": "basic" }))
            .expect("text");
    let before = ctx.text.stats().sanitiser_passes;
    corlith_kernel::display::as_preview(async {
        ctx.text.render(&text).await;
        ctx.text.render(&text).await;
    })
    .await;
    assert_eq!(
        ctx.text.stats().sanitiser_passes,
        before + 2,
        "rendered each time"
    );
    // Nothing was kept: an ordinary render renders it afresh (then keeps it).
    ctx.text.render(&text).await;
    assert_eq!(
        ctx.text.stats().sanitiser_passes,
        before + 3,
        "C8: a preview's text was kept in the shared render cache"
    );
    ctx.text.render(&text).await;
    assert_eq!(ctx.text.stats().sanitiser_passes, before + 3);
}

/// C10: `present` handlers got a preview's unsaved values as the stored item (its real
/// revision, no flag), so a handler that caches or indexes by id published draft text.
#[corlith_db::test]
async fn c10_present_handlers_are_told_a_preview_is_one(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let subtype = stories(ctx).await;
    let alice = writer(ctx, "alice").await;
    let item = ctx
        .entity_access
        .create(
            &alice,
            name("content"),
            name("story"),
            edit("Story", true, json!({ "secret": "s" })),
        )
        .await
        .expect("story");
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorder = Arc::clone(&seen);
    ctx.hooks.register(
        "entity.content.present",
        "probe",
        0,
        handler_fn(move |payload: Value| {
            let recorder = Arc::clone(&recorder);
            async move {
                recorder.lock().expect("lock").push((
                    payload["preview"].clone(),
                    payload["entity"]["revision_id"].clone(),
                ));
                Ok(payload)
            }
        }),
    );
    let visible = ctx
        .display
        .visible_fields(&alice, &item, &subtype)
        .await
        .expect("visible");
    ctx.display
        .render(ctx, &alice, &item, &subtype, "full", &visible)
        .await
        .expect("rendered");
    corlith_kernel::display::as_preview(
        ctx.display
            .render(ctx, &alice, &item, &subtype, "full", &visible),
    )
    .await
    .expect("previewed");
    let seen = seen.lock().expect("lock").clone();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].0, json!(false));
    assert_eq!(seen[0].1, json!(item.revision_id));
    assert_eq!(
        seen[1],
        (json!(true), Value::Null),
        "C10: a preview's present payload looked like the stored item"
    );
}

// -- C9 -------------------------------------------------------------------------------------

async fn copies_of(ctx: &AppContext, account: Uuid) -> usize {
    let rows: Vec<(Uuid,)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .column("id")
                .from(WORKING_COPIES)
                .and_where(Expr::col("account_id").eq(account))
                .to_owned(),
        )
        .await
        .expect("copies");
    rows.len()
}

/// C9: working copies (up to 25 × 1 MiB of unsaved drafts) outlived a deleted or blocked
/// account until they aged out.
#[corlith_db::test]
async fn c9_working_copies_go_with_their_account(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let gone = writer(ctx, "gone").await;
    let blocked = writer(ctx, "blocked").await;
    for who in [&gone, &blocked] {
        working::save(
            ctx,
            who,
            &new_story(),
            "default",
            None,
            None,
            draft(json!({ "secret": "draft" })),
        )
        .await
        .expect("saved");
    }
    let (gone_id, blocked_id) = (gone.user_id().expect("id"), blocked.user_id().expect("id"));
    governance::delete_user(ctx, &Actor::testing_operator(), gone_id)
        .await
        .expect("deleted");
    assert_eq!(
        copies_of(ctx, gone_id).await,
        0,
        "C9: a deleted account's drafts stayed"
    );
    governance::set_user_status(
        ctx,
        &Actor::testing_operator(),
        blocked_id,
        UserStatus::Blocked,
    )
    .await
    .expect("blocked");
    assert_eq!(
        copies_of(ctx, blocked_id).await,
        0,
        "C9: a blocked account's drafts stayed"
    );
    // And the prune removes copies of any account that no longer exists.
    let ghost = writer(ctx, "ghost").await;
    insert_copy(
        ctx,
        &ghost,
        "new:content.story",
        json!({ "title": "x", "published": false, "fields": {} }),
    )
    .await;
    let ghost_id = ghost.user_id().expect("id");
    ctx.db
        .execute(
            &Query::update()
                .table(WORKING_COPIES)
                .value("account_id", Uuid::now_v7())
                .and_where(Expr::col("account_id").eq(ghost_id))
                .to_owned(),
        )
        .await
        .expect("orphaned");
    let pruned = working::prune(ctx).await.expect("pruned");
    assert!(
        pruned >= 1,
        "C9: the prune kept a copy of an account that does not exist"
    );
}

// -- C14 ------------------------------------------------------------------------------------

/// C14: `prepare_form` handlers got the item's hidden fields.
#[corlith_db::test]
async fn c14_prepare_form_handlers_get_no_hidden_field(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let subtype = stories(ctx).await;
    hide(ctx, &["secret"]);
    let admin = administrator(ctx, "root").await;
    let editor = writer(ctx, "editor").await;
    let item: Entity = ctx
        .entity_access
        .create(
            &admin,
            name("content"),
            name("story"),
            edit("Story", true, json!({ "secret": "s" })),
        )
        .await
        .expect("story");
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorder = Arc::clone(&seen);
    ctx.hooks.register(
        "entity.content.prepare_form",
        "probe",
        0,
        handler_fn(move |payload: Value| {
            let recorder = Arc::clone(&recorder);
            async move {
                recorder
                    .lock()
                    .expect("lock")
                    .push(payload["entity"]["fields"].clone());
                Ok(payload)
            }
        }),
    );
    ctx.display
        .offer(&editor, &subtype, Some(&item), "default")
        .await
        .expect("offered");
    let seen = seen.lock().expect("lock").clone();
    assert!(!seen.is_empty());
    assert!(
        seen.iter().all(|fields| fields.get("secret").is_none()),
        "C14: a prepare_form handler got a field hidden from the principal: {seen:?}"
    );
}
