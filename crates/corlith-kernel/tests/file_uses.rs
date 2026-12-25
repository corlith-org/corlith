//! Thirty-first review X3: garbage collection keeps every file something stored names, on
//! every backend. Each test makes one kind of use through the site's normal write path,
//! moves the kernel clock past `media.gc_grace_secs`, runs a collection as the hourly job does
//! and requires the file to be there and served. The tripwire at the end classifies every
//! stored text and JSON column (`corlith_kernel::file_uses::PLACES`).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use axum::http::{HeaderMap, Method, StatusCode};
use corlith_auth::{NewRole, NewUser, Principal};
use corlith_cache::ManualClock;
use corlith_core::Identifier;
use corlith_db::Db;
use corlith_db::sea_query::ExprTrait;
use corlith_entity::{FieldDefinition, Subtype};
use corlith_kernel::editorial::working::{self, Draft, Subject};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::media::{MEDIA_UPLOAD, NewUpload};
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use corlith_media::{FileRecord, Visibility};
use serde_json::{Map, Value, json};

const PASSWORD: &str = "correct horse battery staple";
/// Past the default grace period (6 h).
const PAST_GRACE: Duration = Duration::from_secs(7 * 3600);

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

/// Waits until a pass is held where the test holds it; fails where it never gets there.
async fn reached(held: &tokio::sync::Notify) {
    tokio::time::timeout(Duration::from_secs(60), held.notified())
        .await
        .expect("the pass got to where it is held");
}

fn png(shade: u8) -> Vec<u8> {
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
    // A 2 × 2 grey RGB image.
    let mut raw = Vec::new();
    for _ in 0..2 {
        raw.push(0);
        raw.extend([shade; 6]);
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

/// The site, its clock and a writer who may upload, write notes (with rich text, Markdown
/// and a cover image) and revert them.
struct Site {
    app: App,
    clock: Arc<ManualClock>,
    writer: Principal,
    /// Each upload's own shade: identical bytes of one owner are one file (deduplication).
    shades: std::sync::atomic::AtomicU8,
}

impl Site {
    async fn new(db: Db) -> Self {
        let clock = ManualClock::fixed();
        let app = AppBuilder::testing(db)
            .clock(clock.clone())
            .settings(|settings| {
                settings.media = serde_json::from_value(json!({
                    "upload": { "max_bytes": 64 * 1024, "allowed_types": ["image/png"] },
                    "renditions": [{ "name": "thumb", "operations": [{ "op": "scale", "width": 1 }] }],
                }))
                .expect("media settings");
                settings.api.enabled = true;
            })
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        let subtype = Subtype::new(name("content"), name("note"), "Note")
            .with_field(FieldDefinition::new(
                name("body"),
                "Body",
                name("formatted_text"),
            ))
            .with_field(FieldDefinition::new(name("cover"), "Cover", name("image")));
        ctx.entity_access
            .create_subtype(&Actor::testing_operator(), subtype)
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
                [
                    "content.note.create",
                    "content.note.edit_any",
                    "text.format.rich.use",
                    "text.format.markdown.use",
                    MEDIA_UPLOAD,
                ],
            )
            .await
            .expect("grants");
        let user = ctx
            .users
            .create(
                &corlith_auth::testing::authorized(),
                NewUser::new("wendy", "wendy@example.com", PASSWORD),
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
        // A new site: nothing stored before uses were recorded. Every use below is recorded by
        // its own write, never by this.
        corlith_kernel::file_uses::record_existing(ctx)
            .await
            .expect("recorded");
        Self {
            app,
            clock,
            writer,
            shades: std::sync::atomic::AtomicU8::new(1),
        }
    }

    fn ctx(&self) -> &AppContext {
        self.app.context()
    }

    /// Another account, with a role of its own holding `permissions`.
    async fn account(&self, username: &str, permissions: &[&str]) -> Principal {
        let ctx = self.ctx();
        governance::create_role(
            ctx,
            &Actor::testing_operator(),
            NewRole {
                name: username.to_owned(),
                label: username.to_owned(),
                position: 0,
                is_admin: false,
            },
        )
        .await
        .expect("role");
        ctx.roles
            .set_permissions(
                &corlith_auth::testing::authorized(),
                username,
                permissions.iter().copied(),
            )
            .await
            .expect("grants");
        let user = ctx
            .users
            .create(
                &corlith_auth::testing::authorized(),
                NewUser::new(username, format!("{username}@example.com"), PASSWORD),
            )
            .await
            .expect("user");
        ctx.users
            .assign_roles(&corlith_auth::testing::authorized(), user.id, [username])
            .await
            .expect("roles");
        ctx.access
            .principal_for(Some(user.id))
            .await
            .expect("principal")
    }

    async fn upload(&self) -> FileRecord {
        self.upload_as(&self.writer, Visibility::Public).await
    }

    async fn upload_as(&self, uploader: &Principal, visibility: Visibility) -> FileRecord {
        self.ctx()
            .media
            .upload(
                self.ctx(),
                uploader,
                &Actor::principal(uploader),
                None,
                NewUpload {
                    filename: "picture.png".to_owned(),
                    declared_type: None,
                    visibility,
                },
                &png(self
                    .shades
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst))[..],
            )
            .await
            .expect("uploaded")
    }

    async fn note(&self, fields: Value) -> corlith_entity::Entity {
        self.note_as(&self.writer, fields).await
    }

    async fn note_as(&self, author: &Principal, fields: Value) -> corlith_entity::Entity {
        self.ctx()
            .entity_access
            .create(author, name("content"), name("note"), edit(fields))
            .await
            .expect("note")
    }

    /// The item `id` holds `fields`, with no record of what they name.
    async fn store_unrecorded(&self, id: uuid::Uuid, fields: Value) {
        self.ctx()
            .db
            .execute(
                &corlith_db::sea_query::Query::update()
                    .table("entities")
                    .value("fields", fields)
                    .and_where(corlith_db::sea_query::Expr::col("id").eq(id))
                    .to_owned(),
            )
            .await
            .expect("stored");
    }

    /// `deleter` deletes `file` through the library, as the library's delete button does.
    async fn delete(&self, deleter: &Principal, file: &FileRecord) -> corlith_core::Result<()> {
        self.ctx()
            .media
            .delete(self.ctx(), deleter, &Actor::principal(deleter), file.id)
            .await
            .map(drop)
    }

    /// Time passes on the site's clock and on the database's, which holds and removals are
    /// measured on (thirty-fifth review AB7).
    fn later(&self, by: Duration) {
        self.clock.advance(by);
        self.ctx().media.files().advance_database_clock(by);
    }

    /// The last pass over an erased file's keys falls due and the removal job runs
    /// (thirty-fifth review AB3).
    async fn last_pass(&self) {
        self.later(corlith_media::FINAL_PASS_AFTER + Duration::from_secs(1));
        self.ctx()
            .media
            .remove_objects(self.ctx())
            .await
            .expect("ran");
    }

    /// The grace period passes and a collection runs, as the hourly job runs it.
    async fn collect(&self) {
        self.clock.advance(PAST_GRACE);
        corlith_kernel::file_uses::collect(self.ctx())
            .await
            .expect("collected");
    }

    /// The grace period passes and only the collector runs: what is kept is kept by what the
    /// writes recorded (configuration is not read again first).
    async fn collect_recorded_only(&self) {
        self.clock.advance(PAST_GRACE);
        self.ctx().media.collect_garbage().await.expect("collected");
    }

    /// `file` was collected. (Only the test's own calls collect: a testing application starts no
    /// workers.)
    async fn assert_collected(&self, file: &FileRecord, what: &str) {
        assert!(
            self.ctx()
                .media
                .files()
                .find(&[file.id])
                .await
                .expect("read")
                .is_empty(),
            "{what}: the file was kept"
        );
    }

    /// `file` is still stored and served to anyone (it is public).
    async fn assert_kept(&self, file: &FileRecord, what: &str) {
        let anonymous = self.ctx().access.principal_for(None).await;
        self.assert_kept_for(&anonymous.expect("anonymous"), file, what)
            .await;
    }

    /// `file` is still stored and served to `viewer`.
    async fn assert_kept_for(&self, viewer: &Principal, file: &FileRecord, what: &str) {
        let ctx = self.ctx();
        assert!(
            !ctx.media
                .files()
                .find(&[file.id])
                .await
                .expect("read")
                .is_empty(),
            "{what}: the file was collected"
        );
        let response = ctx
            .media
            .serve(ctx, viewer, file.id, &Method::GET, &HeaderMap::new(), None)
            .await
            .unwrap_or_else(|error| panic!("{what}: not served: {error}"));
        assert_eq!(response.status(), StatusCode::OK, "{what}");
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap_or_else(|error| panic!("{what}: the stored bytes are gone: {error}"));
        assert!(
            body.starts_with(b"\x89PNG\r\n\x1a\n"),
            "{what}: not the stored image"
        );
    }
}

fn edit(fields: Value) -> EntityEdit {
    EntityEdit {
        title: "Note".to_owned(),
        published: true,
        fields: match fields {
            Value::Object(map) => map,
            _ => Map::new(),
        },
    }
}

fn text(format: &str, value: &str) -> Value {
    json!({ "value": value, "format": format })
}

/// A file nothing names is collected once its grace period is over: what the tests below
/// keep, they keep because of the use they make.
#[corlith_db::test]
async fn a_file_nothing_names_is_collected(db: Db) {
    let site = Site::new(db).await;
    let file = site.upload().await;
    site.note(json!({ "body": text("rich", "<p>No picture.</p>") }))
        .await;
    site.collect().await;
    site.assert_collected(&file, "a file nothing names").await;
}

#[corlith_db::test]
async fn an_image_in_rich_text_is_kept(db: Db) {
    let site = Site::new(db).await;
    let file = site.upload().await;
    site.note(json!({
        "body": text("rich", &format!("<p><img src=\"/files/{}\" alt=\"A picture\"></p>", file.id)),
    }))
    .await;
    site.collect().await;
    site.assert_kept(&file, "an image in rich text").await;
}

#[corlith_db::test]
async fn a_link_and_a_rendition_in_rich_text_are_kept(db: Db) {
    let site = Site::new(db).await;
    let linked = site.upload().await;
    let shown = site.upload().await;
    site.note(json!({
        "body": text("rich", &format!(
            "<p><a href=\"/files/{}\">the picture</a> <img src=\"/files/renditions/thumb/{}?exp=1&amp;sig=x\" alt=\"\"></p>",
            linked.id, shown.id
        )),
    }))
    .await;
    site.collect().await;
    site.assert_kept(&linked, "a link in rich text").await;
    site.assert_kept(&shown, "a rendition in rich text").await;
}

#[corlith_db::test]
async fn an_image_in_markdown_is_kept(db: Db) {
    let site = Site::new(db).await;
    let file = site.upload().await;
    site.note(json!({
        "body": text("markdown", &format!("A picture: ![grey](/files/{})", file.id)),
    }))
    .await;
    site.collect().await;
    site.assert_kept(&file, "an image in Markdown").await;
}

/// A revision still names a file the item no longer shows: restoring it must find the file.
#[corlith_db::test]
async fn a_file_an_older_revision_names_is_kept_and_the_revision_restores(db: Db) {
    let site = Site::new(db).await;
    let file = site.upload().await;
    let first = site
        .note(json!({ "cover": { "file_id": file.id, "alt": "Grey" } }))
        .await;
    let ctx = site.ctx();
    let second = ctx
        .entity_access
        .update(
            &site.writer,
            first.id,
            first.revision_id,
            edit(json!({ "cover": null })),
        )
        .await
        .expect("the cover is removed");
    assert!(second.fields.get("cover").is_none_or(Value::is_null));
    site.collect().await;
    site.assert_kept(&file, "a file an older revision names")
        .await;
    let restored = ctx
        .entity_access
        .revert(&site.writer, first.id, first.revision_id)
        .await
        .expect("the older revision is restored with its file");
    assert_eq!(restored.fields["cover"]["file_id"], json!(file.id));
}

#[corlith_db::test]
async fn a_file_a_working_copy_names_is_kept(db: Db) {
    let site = Site::new(db).await;
    let file = site.upload().await;
    let item = site
        .note(json!({ "body": text("rich", "<p>Text.</p>") }))
        .await;
    let mut fields = Map::new();
    fields.insert(
        "cover".to_owned(),
        json!({ "file_id": file.id, "alt": "Grey" }),
    );
    working::save(
        site.ctx(),
        &site.writer,
        &Subject::Item {
            entity_type: name("content"),
            id: item.id,
        },
        "default",
        Some(item.revision_id),
        None,
        Draft {
            title: "Note".to_owned(),
            published: true,
            fields,
        },
    )
    .await
    .expect("autosaved");
    site.collect().await;
    site.assert_kept(&file, "a file a working copy names").await;
    // Once the copy is gone, the file is no longer named, and is collected after its grace.
    working::discard(
        site.ctx(),
        &site.writer,
        &Subject::Item {
            entity_type: name("content"),
            id: item.id,
        },
    )
    .await
    .expect("discarded");
    site.collect().await;
    site.collect().await;
    site.assert_collected(&file, "a file a discarded working copy named")
        .await;
}

#[corlith_db::test]
async fn a_file_a_menu_links_to_is_kept(db: Db) {
    let site = Site::new(db).await;
    let file = site.upload().await;
    let ctx = site.ctx();
    corlith_kernel::paths::create_menu(ctx, &Actor::testing_operator(), "nav", "Navigation")
        .await
        .expect("menu");
    corlith_kernel::paths::save_menu(
        ctx,
        &Actor::testing_operator(),
        "nav",
        "Navigation",
        serde_json::from_value(json!([
            { "id": "leaflet", "title": "Leaflet", "target": { "kind": "path", "path": format!("/files/{}", file.id) } }
        ]))
        .expect("links"),
    )
    .await
    .expect("saved");
    site.collect_recorded_only().await;
    site.assert_kept(&file, "a file a menu links to").await;
}

#[corlith_db::test]
async fn a_file_a_redirect_leads_to_is_kept(db: Db) {
    let site = Site::new(db).await;
    let file = site.upload().await;
    let ctx = site.ctx();
    let redirect = corlith_kernel::paths::save_redirect(
        ctx,
        &Actor::testing_operator(),
        None,
        "/leaflet",
        &format!("/files/{}", file.id),
        302,
    )
    .await
    .expect("redirect");
    site.collect().await;
    site.assert_kept(&file, "a file a redirect leads to").await;
    corlith_kernel::paths::delete_redirect(ctx, &Actor::testing_operator(), redirect.id)
        .await
        .expect("deleted");
    site.collect().await;
    site.assert_collected(&file, "a file a deleted redirect led to")
        .await;
}

/// A configuration document (here a plugin's or a module's own) and a key/value entry name
/// files by id and by address; both are recorded with the write.
#[corlith_db::test]
async fn files_configuration_and_key_value_entries_name_are_kept(db: Db) {
    let site = Site::new(db).await;
    let by_document = site.upload().await;
    let by_entry = site.upload().await;
    let ctx = site.ctx();
    ctx.config
        .set(
            "example.banner",
            &json!({ "image": by_document.id, "caption": "Hello" }),
        )
        .await
        .expect("document");
    ctx.kv
        .namespace(name("plugin_banner"))
        .set(
            "settings",
            &json!({ "background": format!("/files/{}", by_entry.id) }),
        )
        .await
        .expect("entry");
    site.collect_recorded_only().await;
    site.assert_kept(&by_document, "a file a configuration document names")
        .await;
    site.assert_kept(&by_entry, "a file a key/value entry names")
        .await;
    // Removing them releases the files.
    ctx.config.delete("example.banner").await.expect("removed");
    ctx.kv
        .namespace(name("plugin_banner"))
        .delete("settings")
        .await
        .expect("removed");
    site.collect().await;
    site.assert_collected(&by_document, "a document's file once it is removed")
        .await;
    site.assert_collected(&by_entry, "an entry's file once it is removed")
        .await;
}

/// A configuration import names a file: recorded in the import's transaction.
#[corlith_db::test]
async fn a_file_an_imported_document_names_is_kept(db: Db) {
    let site = Site::new(db).await;
    let file = site.upload().await;
    let ctx = site.ctx();
    let dir = tempfile::tempdir().expect("dir");
    ctx.config.export_to_dir(dir.path()).await.expect("export");
    std::fs::write(
        dir.path().join("example.banner.yml"),
        format!("image: /files/{}\n", file.id),
    )
    .expect("written");
    ctx.config
        .import_from_dir(dir.path())
        .await
        .expect("imported");
    site.collect_recorded_only().await;
    site.assert_kept(&file, "a file an imported document names")
        .await;
}

/// Existing sites: what was stored before uses were recorded (written here past the stores)
/// is recorded before anything is collected, and nothing is collected until it is.
#[corlith_db::test]
async fn existing_uses_are_recorded_before_anything_is_collected(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let in_text = site.upload().await;
    let in_config = site.upload().await;
    let note = site
        .note(json!({ "body": text("rich", "<p>Text.</p>") }))
        .await;
    // Stored as an older version of the site would have: no record of what it names.
    ctx.db
        .execute(
            &corlith_db::sea_query::Query::update()
                .table("entities")
                .value(
                    "fields",
                    json!({ "body": text("rich", &format!("<p><img src=\"/files/{}\" alt=\"\"></p>", in_text.id)) }),
                )
                .and_where(corlith_db::sea_query::Expr::col("id").eq(note.id))
                .to_owned(),
        )
        .await
        .expect("stored");
    ctx.db
        .execute(
            &corlith_db::sea_query::Query::insert()
                .into_table("config")
                .columns(["name", "data", "updated_at"])
                .values_panic([
                    "example.old".into(),
                    json!({ "logo": in_config.id }).into(),
                    corlith_db::Timestamp::now().into(),
                ])
                .to_owned(),
        )
        .await
        .expect("stored");
    // As on a site upgraded from before uses were recorded: not marked recorded.
    ctx.kv
        .namespace(name("media"))
        .delete("file_uses_recorded")
        .await
        .expect("unmarked");
    assert!(
        !corlith_kernel::file_uses::recorded(ctx)
            .await
            .expect("read")
    );
    // Such a site collects nothing until what it stored is recorded.
    site.clock.advance(PAST_GRACE);
    assert_eq!(ctx.media.collect_garbage().await.expect("ran"), 0);
    site.collect().await;
    assert!(
        corlith_kernel::file_uses::recorded(ctx)
            .await
            .expect("read")
    );
    site.assert_kept(&in_text, "a file older text names").await;
    site.assert_kept(&in_config, "a file an older document names")
        .await;
}

// ---------------------------------------------------------------------------------------
// Thirty-second review Y1: what keeps a file must not pin it against its owner
// ---------------------------------------------------------------------------------------

/// The permissions of an account that writes its own notes and may attach no file.
const NOTE_WRITER: &[&str] = &[
    "content.note.create",
    "content.note.edit_own",
    "text.format.rich.use",
];

/// Past [`corlith_media::RECENT_CLAIM`]: a save that just claimed or released a file holds
/// deletion back that long.
const PAST_CLAIM: Duration = Duration::from_secs(180);

fn link_to(file: &FileRecord) -> Value {
    text(
        "rich",
        &format!("<p><a href=\"/files/{}\">see</a></p>", file.id),
    )
}

/// Y1 (exploit, the pin): an account that may write an item but may not attach someone else's
/// file names it in its own text. Before, that name — and, once removed, the item's revisions —
/// kept the file for as long as the item existed: neither its owner nor an administrator could
/// delete it. A name written by someone who may not attach the file never refuses its owner's
/// deletion; an earlier revision's name never does either.
#[corlith_db::test]
async fn y1_naming_someone_elses_file_does_not_pin_it(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let mallory = site.account("mallory", NOTE_WRITER).await;
    let administrator = site
        .account("librarian", &[corlith_kernel::media::MEDIA_ADMINISTER])
        .await;
    // Named, and the name stays.
    let kept_named = site.upload_as(&site.writer, Visibility::Private).await;
    let live = site
        .note_as(&mallory, json!({ "body": link_to(&kept_named) }))
        .await;
    // Named, then the name is removed (only the item's earlier revision names it).
    let named_once = site.upload_as(&site.writer, Visibility::Private).await;
    let pinned = site
        .note_as(&mallory, json!({ "body": link_to(&named_once) }))
        .await;
    ctx.entity_access
        .update(
            &mallory,
            pinned.id,
            pinned.revision_id,
            edit(json!({ "body": text("rich", "<p>Nothing.</p>") })),
        )
        .await
        .expect("the name is removed");
    site.clock.advance(PAST_CLAIM);
    site.delete(&site.writer, &kept_named)
        .await
        .expect("the owner deletes her file although a text she did not write names it");
    site.delete(&administrator, &named_once)
        .await
        .expect("an administrator deletes a file only an earlier revision names");
    // The text that named the file still reads; its link leads nowhere.
    let page = ctx
        .entity_access
        .load(&mallory, live.id, corlith_kernel::Operation::View)
        .await
        .expect("the naming item still loads");
    assert_eq!(page.id, live.id);
}

/// Y1: a name its owner (or anyone who may attach the file) writes keeps the file in use: the
/// library refuses to delete it while the text names it, and lets it go once the text no
/// longer does, although an earlier revision still names it.
#[corlith_db::test]
async fn y1_a_name_someone_may_attach_keeps_the_file_until_the_text_drops_it(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let file = site.upload().await;
    let note = site.note(json!({ "body": link_to(&file) })).await;
    site.clock.advance(PAST_CLAIM);
    assert!(
        matches!(
            site.delete(&site.writer, &file).await,
            Err(corlith_core::Error::Conflict(_))
        ),
        "a file live text names is in use"
    );
    ctx.entity_access
        .update(
            &site.writer,
            note.id,
            note.revision_id,
            edit(json!({ "body": text("rich", "<p>Gone.</p>") })),
        )
        .await
        .expect("the name is removed");
    site.clock.advance(PAST_CLAIM);
    site.delete(&site.writer, &file)
        .await
        .expect("only an earlier revision names it: its owner may delete it");
}

/// `saver` saves `item` again as it is, under `title` (and `published`).
async fn resave(
    ctx: &AppContext,
    saver: &Principal,
    item: &corlith_entity::Entity,
    title: &str,
    published: bool,
) -> corlith_entity::Entity {
    let stored = ctx.entities.get_raw(item.id).await.expect("stored");
    ctx.entity_access
        .update(
            saver,
            stored.id,
            stored.revision_id,
            EntityEdit {
                title: title.to_owned(),
                published,
                fields: stored.fields.clone(),
            },
        )
        .await
        .expect("saved")
}

/// Z1 (exploit): a cited name became a pin through ordinary work. Mallory, who may not attach
/// the writer's file, names it in an unpublished note (`~cited`). A moderator who administers
/// files publishes the note, and an administrator fixes a typo in it. Before, each save decided
/// the marker again for whoever saved last: the moderator's publish turned the name into
/// `~named`, which stuck, and the owner could no longer delete her own file. A name a save does
/// not introduce keeps the marker it had; the deletion's audit record counts what named the
/// file.
#[corlith_db::test]
async fn z1_a_privileged_save_does_not_turn_someone_elses_citation_into_a_pin(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let mallory = site.account("mallory", NOTE_WRITER).await;
    let moderator = site
        .account(
            "moderator",
            &[
                "content.note.edit_any",
                "text.format.rich.use",
                corlith_kernel::media::MEDIA_ADMINISTER,
            ],
        )
        .await;
    let administrator = site
        .account(
            "typist",
            &[
                "content.note.edit_any",
                "text.format.rich.use",
                corlith_kernel::media::MEDIA_ADMINISTER,
                MEDIA_UPLOAD,
            ],
        )
        .await;
    let file = site.upload().await;
    let draft = ctx
        .entity_access
        .create(
            &mallory,
            name("content"),
            name("note"),
            EntityEdit {
                title: "Draft".to_owned(),
                published: false,
                fields: json!({ "body": link_to(&file) })
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
            },
        )
        .await
        .expect("Mallory's draft");
    let published = resave(ctx, &moderator, &draft, "Draft", true).await;
    resave(ctx, &administrator, &published, "Drafted", true).await;
    let markers: Vec<String> = ctx
        .media
        .files()
        .references(file.id)
        .await
        .expect("read")
        .into_iter()
        .filter(|reference| reference.entity_id == draft.id)
        .map(|reference| reference.field_name)
        .collect();
    assert_eq!(
        markers,
        vec![corlith_media::CITED.to_owned()],
        "the moderator's and the administrator's saves decided the name again"
    );
    site.clock.advance(PAST_CLAIM);
    site.delete(&site.writer, &file)
        .await
        .expect("the owner deletes her file: someone else's text, saved by others since, cites it");
    let records = audit_of(ctx, file.id).await;
    let deleted = records
        .iter()
        .find(|entry| {
            entry.action == "media.delete" && entry.summary["phase"] == json!("completed")
        })
        .expect("the deletion is audited");
    assert_eq!(
        deleted.summary["named_by"]["cited"],
        json!(1),
        "{}",
        deleted.summary
    );
}

/// Z1 (the reverse): a name in use is not demoted by a later save of someone who may not
/// attach the file. The writer names her own file (`~named`); an editor who may edit any note
/// but attach no file fixes a typo. The name stays in use and the library still refuses to
/// delete the file.
#[corlith_db::test]
async fn z1_a_save_by_someone_who_may_not_attach_does_not_demote_a_name_in_use(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let editor = site
        .account(
            "corrector",
            &["content.note.edit_any", "text.format.rich.use"],
        )
        .await;
    let file = site.upload().await;
    let note = site.note(json!({ "body": link_to(&file) })).await;
    resave(ctx, &editor, &note, "Note, corrected", true).await;
    let markers: Vec<String> = ctx
        .media
        .files()
        .references(file.id)
        .await
        .expect("read")
        .into_iter()
        .filter(|reference| reference.entity_id == note.id)
        .map(|reference| reference.field_name)
        .collect();
    assert_eq!(markers, vec![corlith_media::NAMED.to_owned()]);
    site.clock.advance(PAST_CLAIM);
    assert!(
        matches!(
            site.delete(&site.writer, &file).await,
            Err(corlith_core::Error::Conflict(_))
        ),
        "a name in use was demoted by a save that did not introduce it"
    );
}

/// More distinct candidate ids than SQLite binds in one statement (32 766), with `real` last,
/// 33 003 in all.
fn many_ids(real: &FileRecord) -> Vec<String> {
    let mut ids: Vec<String> = (0..33_002)
        .map(|_| uuid::Uuid::new_v4().simple().to_string())
        .collect();
    ids.push(real.id.simple().to_string());
    ids
}

/// Z4 (exploit): every `IN (…)` list built from what a value names was bound whole, so a value
/// naming more candidate ids than a backend binds failed its save with an internal error, and
/// once stored, failed every pass before collection. They are bound a slice at a time now:
/// the document and the item save, the file they name is kept, and collection runs.
#[corlith_db::test]
async fn z4_a_value_naming_more_ids_than_a_backend_binds_saves_and_keeps_its_file(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let in_document = site.upload().await;
    let in_text = site.upload().await;
    ctx.config
        .set("example.many", &json!({ "ids": many_ids(&in_document) }))
        .await
        .expect("a document naming very many ids is saved");
    // A text field takes at most 512 KiB, about 15 000 ids: three of them name more than a
    // statement binds.
    let subtype = Subtype::new(name("content"), name("long"), "Long")
        .with_field(FieldDefinition::new(name("a"), "A", name("formatted_text")))
        .with_field(FieldDefinition::new(name("b"), "B", name("formatted_text")))
        .with_field(FieldDefinition::new(name("c"), "C", name("formatted_text")));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("subtype");
    let author = site
        .account(
            "author",
            &["content.long.create", "text.format.markdown.use"],
        )
        .await;
    let ids = many_ids(&in_text);
    let part = |n: usize| text("markdown", &ids[n * 11_001..(n + 1) * 11_001].join(" "));
    ctx.entity_access
        .create(
            &author,
            name("content"),
            name("long"),
            edit(json!({ "a": part(0), "b": part(1), "c": part(2) })),
        )
        .await
        .expect("an item naming very many ids is saved");
    site.collect().await;
    site.assert_kept(&in_document, "a file a long document names")
        .await;
    site.assert_kept(&in_text, "a file a long text names").await;
    // More than the cap of what may count as in use: kept, but pinning nothing.
    assert!(
        ctx.media
            .files()
            .references(in_text.id)
            .await
            .expect("read")
            .iter()
            .any(|reference| reference.field_name == corlith_media::UNDECIDED),
        "a value naming more than the cap pins nothing new (kept only, not decided)"
    );
}

/// The markers `file` is recorded under for `item` (not its revisions).
async fn markers(site: &Site, file: &FileRecord, item: uuid::Uuid) -> Vec<String> {
    site.ctx()
        .media
        .files()
        .references(file.id)
        .await
        .expect("read")
        .into_iter()
        .filter(|reference| reference.entity_id == item)
        .map(|reference| reference.field_name)
        .collect()
}

/// Thirty-fourth review AA8 (exploit): a name introduced by a save whose values name more
/// candidates than can count as in use was recorded `~cited` and kept that marker for good, so
/// the file owner's own embed stayed deletable after the value shrank. The name is now left
/// undecided and decided by the next save that can be read in full: the owner's own embed is in
/// use then, and its deletion through the library is refused.
#[corlith_db::test]
async fn aa8_a_name_an_oversized_save_introduced_is_decided_once_the_value_fits(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let file = site.upload().await;
    let mut ids = many_ids(&file);
    ids.drain(..ids.len() - 10_500);
    let note = site
        .note(json!({ "body": text("markdown", &ids.join(" ")) }))
        .await;
    assert_eq!(
        markers(&site, &file, note.id).await,
        vec![corlith_media::UNDECIDED]
    );
    ctx.entity_access
        .update(
            &site.writer,
            note.id,
            note.revision_id,
            edit(json!({ "body": link_to(&file) })),
        )
        .await
        .expect("the value shrinks");
    assert!(
        markers(&site, &file, note.id)
            .await
            .contains(&corlith_media::NAMED.to_owned()),
        "decided for the writer, who may attach their own file"
    );
    site.clock.advance(PAST_CLAIM);
    assert!(
        site.delete(&site.writer, &file).await.is_err(),
        "a file in use is not deleted through the library"
    );
}

/// AA8: a name the pass that records what older versions stored first recorded is not decided
/// for anyone (who introduced it is not known): it is kept only, and the next save that names
/// it decides it for its writer.
#[corlith_db::test]
async fn aa8_a_name_the_pass_recorded_is_decided_by_the_next_save(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let file = site.upload().await;
    let note = site
        .note(json!({ "body": text("rich", "<p>Text.</p>") }))
        .await;
    // Stored as an older version of the site would have: no record of what it names.
    ctx.db
        .execute(
            &corlith_db::sea_query::Query::update()
                .table("entities")
                .value("fields", json!({ "body": link_to(&file) }))
                .and_where(corlith_db::sea_query::Expr::col("id").eq(note.id))
                .to_owned(),
        )
        .await
        .expect("stored");
    corlith_kernel::file_uses::record_existing(ctx)
        .await
        .expect("recorded");
    assert_eq!(
        markers(&site, &file, note.id).await,
        vec![corlith_media::UNDECIDED]
    );
    ctx.entity_access
        .update(
            &site.writer,
            note.id,
            note.revision_id,
            edit(json!({ "body": link_to(&file) })),
        )
        .await
        .expect("saved again");
    assert!(
        markers(&site, &file, note.id)
            .await
            .contains(&corlith_media::NAMED.to_owned()),
        "decided by the save that names it"
    );
}

/// Thirty-fifth review AB5 (exploit): Z1 by cooperation. A co-editor who may not attach the
/// writer's file pads a shared note past the cap of what may count as in use and, in the same
/// save, names that file: the name is left undecided. A moderator who administers files trims
/// the padding and saves. Before, the moderator's save decided the name for the moderator — in
/// use — and the file's owner could no longer delete her file. An undecided name is now decided
/// with the rights of the account that introduced it: kept only.
#[corlith_db::test]
async fn ab5_an_undecided_name_is_decided_for_whoever_introduced_it(db: Db) {
    let site = Site::new(db).await;
    let mallory = site.account("mallory", NOTE_WRITER).await;
    let (file, padded) = undecided_name(&site, &mallory).await;
    assert_eq!(
        trimmed_by_a_moderator(&site, &file, &padded).await,
        vec![corlith_media::CITED],
        "decided for the moderator, not for the co-editor who introduced the name"
    );
    site.clock.advance(PAST_CLAIM);
    site.delete(&site.writer, &file)
        .await
        .expect("the owner deletes her file: only someone else's citation names it");
}

/// AB5's scenario: `introducer`, who may not attach the writer's file, pads a shared note past
/// the cap of what may count as in use and, in the same save, names that file: the name is left
/// undecided. Returns the file and the note.
async fn undecided_name(
    site: &Site,
    introducer: &Principal,
) -> (FileRecord, corlith_entity::Entity) {
    let file = site.upload().await;
    let mut ids = many_ids(&file);
    ids.drain(..ids.len() - 10_500);
    let padded = site
        .note_as(
            introducer,
            json!({ "body": text("rich", &format!("<p>{}</p>", ids.join(" "))) }),
        )
        .await;
    assert_eq!(
        markers(site, &file, padded.id).await,
        vec![corlith_media::UNDECIDED]
    );
    (file, padded)
}

/// A moderator, who administers files.
async fn moderator(site: &Site) -> Principal {
    site.account(
        "moderator",
        &[
            "content.note.edit_any",
            "text.format.rich.use",
            corlith_kernel::media::MEDIA_ADMINISTER,
        ],
    )
    .await
}

/// A moderator (made now) trims `padded`'s padding and saves: the markers of `file` on the note
/// after that save.
async fn trimmed_by_a_moderator(
    site: &Site,
    file: &FileRecord,
    padded: &corlith_entity::Entity,
) -> Vec<String> {
    trimmed_by(site, &moderator(site).await, file, padded).await
}

/// `moderator` trims `padded`'s padding and saves: the markers of `file` on the note after that
/// save.
async fn trimmed_by(
    site: &Site,
    moderator: &Principal,
    file: &FileRecord,
    padded: &corlith_entity::Entity,
) -> Vec<String> {
    site.ctx()
        .entity_access
        .update(
            moderator,
            padded.id,
            padded.revision_id,
            edit(json!({ "body": link_to(file) })),
        )
        .await
        .expect("the moderator trims the padding");
    markers(site, file, padded.id).await
}

/// Thirty-sixth review AC2: the introducer's rights were read on a second connection of the pool
/// while the save held its write transaction's. On a pool of one connection, such a save waited
/// for a connection it held itself until the pool gave up, and failed. They are now read through
/// the save's own transaction.
#[tokio::test]
async fn ac2_deciding_an_undecided_name_needs_no_second_connection() {
    let url = corlith_db::testing::test_database_url().expect("a test database URL");
    let database = corlith_db::testing::TestDatabase::create_sized(&url, 1)
        .await
        .expect("database");
    let work = async {
        let site = Site::new(database.db()).await;
        let mallory = site.account("mallory", NOTE_WRITER).await;
        let (file, padded) = undecided_name(&site, &mallory).await;
        assert_eq!(
            trimmed_by_a_moderator(&site, &file, &padded).await,
            vec![corlith_media::CITED]
        );
    };
    tokio::time::timeout(Duration::from_secs(120), work)
        .await
        .expect("the save never waits for a second connection");
    database.drop_database().await.expect("dropped");
}

/// Thirty-sixth review AC6: a name introduced by an account that is blocked, or deleted, by the
/// time a later save could decide it stays undecided — kept only, never in use — whoever saves.
#[corlith_db::test]
async fn ac6_a_blocked_or_deleted_introducers_name_stays_undecided(db: Db) {
    let site = Site::new(db).await;
    let blocked = site.account("blocked", NOTE_WRITER).await;
    let deleted = site.account("deleted", NOTE_WRITER).await;
    let first = undecided_name(&site, &blocked).await;
    let second = undecided_name(&site, &deleted).await;
    let ctx = site.ctx();
    let id = |principal: &Principal| principal.user_id().expect("an account");
    governance::set_user_status(
        ctx,
        &Actor::testing_operator(),
        id(&blocked),
        corlith_auth::UserStatus::Blocked,
    )
    .await
    .expect("blocked");
    governance::delete_user(ctx, &Actor::testing_operator(), id(&deleted))
        .await
        .expect("deleted");
    let moderator = moderator(&site).await;
    assert_eq!(
        trimmed_by(&site, &moderator, &first.0, &first.1).await,
        vec![corlith_media::UNDECIDED],
        "a blocked introducer decides nothing"
    );
    assert_eq!(
        trimmed_by(&site, &moderator, &second.0, &second.1).await,
        vec![corlith_media::UNDECIDED],
        "a deleted introducer decides nothing"
    );
    site.clock.advance(PAST_CLAIM);
    site.delete(&site.writer, &first.0)
        .await
        .expect("an undecided name never refuses its owner's deletion");
}

/// Thirty-sixth review AC6 (the owner decision in ROADMAP): a name is decided with its
/// introducer's rights as they are when a save decides it, not as they were when it was written.
/// An introducer who gains the right to attach the file meanwhile turns their old name into a
/// use on the next full save of the item.
#[corlith_db::test]
async fn ac6_an_undecided_name_is_decided_with_its_introducers_rights_as_they_are_now(db: Db) {
    let site = Site::new(db).await;
    let mallory = site.account("mallory", NOTE_WRITER).await;
    let (file, padded) = undecided_name(&site, &mallory).await;
    site.ctx()
        .roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            "mallory",
            NOTE_WRITER
                .iter()
                .copied()
                .chain([corlith_kernel::media::MEDIA_ADMINISTER]),
        )
        .await
        .expect("grants");
    assert_eq!(
        trimmed_by_a_moderator(&site, &file, &padded).await,
        vec![corlith_media::NAMED],
        "decided with the rights the introducer holds now"
    );
}

/// Z4: a stored place whose recording fails stopped every pass, silently but for the log, and
/// collection with it. Now the other places are still recorded, nothing is collected while one
/// fails, and the place is listed (and a warning stands) until it is recorded.
#[corlith_db::test]
async fn z4_a_place_that_cannot_be_recorded_holds_collection_and_is_listed(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let named = site.upload().await;
    let garbage = site.upload().await;
    ctx.config
        .set("example.after", &json!({ "image": named.id }))
        .await
        .expect("a document");
    ctx.config
        .set("example.broken", &json!({ "note": "nothing" }))
        .await
        .expect("a document");
    ctx.media
        .uses()
        .fail_recording_of(Some("config:example.broken".to_owned()));
    site.collect().await;
    assert!(
        !ctx.media
            .files()
            .find(&[garbage.id])
            .await
            .expect("read")
            .is_empty(),
        "nothing is collected while a place cannot be read"
    );
    let listed = corlith_kernel::file_uses::unreadable(ctx)
        .await
        .expect("read");
    assert_eq!(listed.total, 1);
    assert_eq!(listed.listed, vec!["config:example.broken".to_owned()]);
    assert!(
        corlith_kernel::warnings::standing(ctx)
            .await
            .iter()
            .any(|warning| warning.contains("could not be read"))
    );
    site.assert_kept(&named, "a file a document after the broken one names")
        .await;
    ctx.media.uses().fail_recording_of(None);
    site.collect().await;
    site.assert_collected(&garbage, "collection runs again")
        .await;
    assert_eq!(
        corlith_kernel::file_uses::unreadable(ctx)
            .await
            .expect("read")
            .total,
        0
    );
    assert!(
        !corlith_kernel::warnings::standing(ctx)
            .await
            .iter()
            .any(|warning| warning.contains("could not be read"))
    );
}

/// Z12: removing a field from a subtype strips its values from every item, past the entity
/// storage. Before, the field's rows of `file_references` stayed: a file only that field showed
/// stayed "in use", and its owner could not delete it until each item was saved again. The
/// strip now records the items as a save does, in its transaction.
#[corlith_db::test]
async fn z12_removing_a_field_releases_the_files_its_values_showed(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let file = site.upload().await;
    let note = site
        .note(json!({ "cover": { "file_id": file.id, "alt": "Grey" } }))
        .await;
    let subtype = ctx
        .subtypes
        .get(&name("content"), &name("note"))
        .await
        .expect("subtype");
    let without_cover = Subtype {
        fields: subtype
            .fields
            .iter()
            .filter(|field| field.name.as_str() != "cover")
            .cloned()
            .collect(),
        ..subtype
    };
    ctx.entity_access
        .update_subtype(&Actor::testing_operator(), without_cover)
        .await
        .expect("the field is removed");
    assert!(
        !ctx.entities
            .get_raw(note.id)
            .await
            .expect("stored")
            .fields
            .contains_key("cover"),
        "the value is stripped"
    );
    let shown: Vec<String> = ctx
        .media
        .files()
        .references(file.id)
        .await
        .expect("read")
        .into_iter()
        .filter(|reference| reference.entity_id == note.id)
        .map(|reference| reference.field_name)
        .collect();
    assert!(
        shown.is_empty(),
        "a removed field still shows the file: {shown:?}"
    );
    site.clock.advance(PAST_CLAIM);
    site.delete(&site.writer, &file)
        .await
        .expect("only the item's earlier revision names the file now");
}

/// Y1 (exploit, card trimming): an account card keeps five revisions. A portrait replaced
/// more than five saves ago is named by no revision that exists, yet it was kept — and
/// refused deletion — until the account was deleted. Once no kept revision names it, it is
/// collected like any file nothing names.
#[corlith_db::test]
async fn y1_a_portrait_no_kept_card_revision_names_is_collected(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let ada = site
        .account(
            "ada",
            &[corlith_kernel::cards::CARDS_EDIT_OWN, MEDIA_UPLOAD],
        )
        .await;
    let account = ada.user_id().expect("an account");
    let old = site.upload_as(&ada, Visibility::Private).await;
    let new = site.upload_as(&ada, Visibility::Private).await;
    let save = |portrait: &FileRecord, n: usize| {
        let ada = ada.clone();
        let portrait = portrait.id;
        async move {
            let revision = corlith_kernel::cards::card_of(ctx, account)
                .await
                .expect("reads")
                .map(|card| card.revision_id);
            let terms = corlith_kernel::cards::Consent::offered(
                &corlith_kernel::cards::settings(ctx)
                    .await
                    .expect("settings"),
                &corlith_kernel::cards::subtype(ctx).await.expect("subtype"),
            );
            corlith_kernel::cards::save(
                ctx,
                &ada,
                &Actor::unattended(account),
                account,
                revision,
                EntityEdit {
                    title: format!("Ada {n}"),
                    published: false,
                    fields: json!({ "portrait": { "file_id": portrait, "alt": "Ada" } })
                        .as_object()
                        .cloned()
                        .unwrap_or_default(),
                },
                Some(terms),
            )
            .await
            .expect("saves her card")
        }
    };
    save(&old, 0).await;
    for n in 1..=corlith_kernel::cards::KEPT_REVISIONS {
        save(&new, n).await;
    }
    let card = corlith_kernel::cards::card_of(ctx, account)
        .await
        .expect("reads")
        .expect("a card");
    assert!(
        ctx.entities
            .revisions(card.id)
            .await
            .expect("revisions")
            .iter()
            .all(|revision| revision.fields["portrait"]["file_id"] == json!(new.id)),
        "no kept revision names the old portrait"
    );
    // The first run forgets what trimmed revisions named; the old portrait's grace period
    // starts; the next run past it collects the portrait.
    site.collect().await;
    site.collect().await;
    site.assert_collected(&old, "a portrait no kept revision names")
        .await;
    site.assert_kept_for(&ada, &new, "the portrait the card shows")
        .await;
}

/// `principal`'s actor from a session that has just confirmed who it is.
fn stepped_up(principal: &Principal) -> Actor {
    Actor::principal(principal).from_origin(
        governance::Origin::testing(governance::Bearer::Session, true)
            .with_session("0123456789abcdef".to_owned()),
    )
}

/// The audit records of `file` (newest first), as an administrator reads them.
async fn audit_of(ctx: &AppContext, file: uuid::Uuid) -> Vec<governance::AuditEntry> {
    let administrator = Principal {
        is_admin: true,
        ..Principal::anonymous(Vec::<String>::new())
    };
    governance::audit_log_for(
        ctx,
        &administrator,
        &governance::AuditQuery {
            search: Some(file.to_string()),
            limit: 20,
            ..governance::AuditQuery::default()
        },
    )
    .await
    .expect("audit")
    .entries
}

/// The stored objects of `file` on the site's files directory: its original and its `thumb`
/// rendition (made now), each checked to be there.
async fn stored_objects(site: &Site, file: &FileRecord) -> Vec<std::path::PathBuf> {
    let ctx = site.ctx();
    let rendition = ctx
        .media
        .media()
        .derivatives
        .generate("thumb", file)
        .await
        .expect("a real rendition");
    let root = ctx
        .media
        .settings()
        .local_root
        .clone()
        .expect("the files directory");
    let paths = vec![
        file.storage_key.path_below(&root),
        rendition.storage_key.path_below(&root),
    ];
    for path in &paths {
        assert!(path.is_file(), "{} is stored", path.display());
    }
    paths
}

/// While held, the stored object at a path cannot be deleted, as with a permission error of the
/// files directory: on Windows a handle that does not share deletion is kept open; on Unix the
/// directory is made read-only (restored when dropped).
struct Undeletable {
    #[cfg(windows)]
    _handle: std::fs::File,
    #[cfg(unix)]
    dir: std::path::PathBuf,
}

impl Undeletable {
    fn hold(path: &std::path::Path) -> Self {
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_SHARE_READ only: no other handle may delete the file meanwhile.
            let handle = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(path)
                .expect("held open");
            Self { _handle: handle }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = path.parent().expect("a directory").to_path_buf();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500))
                .expect("permissions");
            Self { dir }
        }
    }
}

#[cfg(unix)]
impl Drop for Undeletable {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.dir, std::fs::Permissions::from_mode(0o750));
    }
}

/// Y1 (erasure): a person asks for their photo to be removed, and an item, its revisions and
/// the site's configuration name it. Before, no path could delete it. An administrator holding
/// `media.purge` erases it — behind the step-up, audited with what named it — and every reader
/// copes: the bytes and a real rendition leave the store and are not served, the item loads
/// without it, and a revision that named it is restored, into an item that no longer names it,
/// without it (the `restoring` allowance; thirty-third review "Tests").
#[corlith_db::test]
async fn y1_an_administrator_erases_a_file_whatever_names_it(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let purger = site
        .account(
            "eraser",
            &[
                corlith_kernel::media::MEDIA_PURGE,
                corlith_kernel::media::MEDIA_ADMINISTER,
            ],
        )
        .await;
    let photo = site.upload().await;
    let objects = stored_objects(&site, &photo).await;
    let first = site
        .note(json!({
            "cover": { "file_id": photo.id, "alt": "Grey" },
            "body": link_to(&photo),
        }))
        .await;
    let second = ctx
        .entity_access
        .update(
            &site.writer,
            first.id,
            first.revision_id,
            edit(json!({ "cover": { "file_id": photo.id, "alt": "Still grey" } })),
        )
        .await
        .expect("saved again");
    ctx.config
        .set("example.banner", &json!({ "image": photo.id }))
        .await
        .expect("a document names it");
    let (usage, more) = ctx
        .media
        .usage(ctx, &purger, photo.id)
        .await
        .expect("what names it");
    // The field and the document, which use it live, first; the item's two revisions, which
    // this purger may not read, as one place that keeps the file (thirty-third review Z8).
    let kinds: Vec<(&str, bool)> = usage.iter().map(|place| (place.kind, place.live)).collect();
    assert_eq!(more, 0);
    assert!(
        kinds.contains(&("field", true))
            && kinds.contains(&("configuration", true))
            && kinds[2] == ("hidden", false)
            && kinds.len() == 3,
        "the purger is shown what names the file first: {usage:?}"
    );
    // The item stops naming the file: only its earlier revisions do.
    let current = ctx
        .entity_access
        .update(
            &site.writer,
            second.id,
            second.revision_id,
            edit(json!({ "body": text("rich", "<p>No picture.</p>") })),
        )
        .await
        .expect("the file is taken out");
    // Not without the permission (asked first: thirty-third review Z9), not without the
    // step-up.
    let refused = ctx
        .media
        .purge(ctx, &site.writer, &Actor::principal(&site.writer), photo.id)
        .await;
    assert!(
        matches!(refused, Err(corlith_core::Error::AccessDenied(_))),
        "media.purge is needed, before any password is asked: {refused:?}"
    );
    let refused = ctx
        .media
        .purge(ctx, &purger, &Actor::principal(&purger), photo.id)
        .await;
    assert!(
        matches!(&refused, Err(corlith_core::Error::Validation(errors)) if !errors.get(governance::STEP_UP_FIELD).is_empty()),
        "a session that has not confirmed who it is: {refused:?}"
    );
    assert!(
        !ctx.media
            .files()
            .find(&[photo.id])
            .await
            .expect("read")
            .is_empty()
    );
    let purged = ctx
        .media
        .purge(ctx, &purger, &stepped_up(&purger), photo.id)
        .await
        .expect("erased");
    assert_eq!(purged.pending, 0, "the store confirmed every object gone");
    // Gone, with what named it, from the database and from the store.
    assert!(
        ctx.media
            .files()
            .find(&[photo.id])
            .await
            .expect("read")
            .is_empty()
    );
    assert!(
        ctx.media
            .files()
            .references(photo.id)
            .await
            .expect("read")
            .is_empty()
    );
    for path in &objects {
        assert!(!path.exists(), "{} is still stored", path.display());
    }
    let anonymous = ctx.access.principal_for(None).await.expect("anonymous");
    assert!(matches!(
        ctx.media
            .serve(
                ctx,
                &anonymous,
                photo.id,
                &Method::GET,
                &HeaderMap::new(),
                None
            )
            .await,
        Err(corlith_core::Error::NotFound(_))
    ));
    let view = ctx.media.view(&photo);
    assert!(!view.renditions.is_empty(), "a rendition is configured");
    for url in view.renditions.values() {
        let (path, query) = url.split_once('?').unwrap_or((url, ""));
        let rendition = path.split('/').nth(3).expect("a rendition name");
        assert!(
            ctx.media
                .serve_rendition(
                    rendition,
                    photo.id,
                    &Method::GET,
                    &HeaderMap::new(),
                    Some(query)
                )
                .await
                .is_err(),
            "a purged file's rendition is not served"
        );
    }
    // Audited: asked for, with what named it, then complete — and nothing that identifies the
    // erased content (thirty-third review Z6).
    let records = audit_of(ctx, photo.id).await;
    let completed = records
        .iter()
        .find(|entry| entry.action == "media.purge" && entry.summary["phase"] == json!("completed"))
        .expect("the purge is audited");
    assert!(completed.summary["named_by"]["revisions"].as_u64() >= Some(2));
    assert_eq!(completed.summary["erasure"], json!("requested"));
    // Complete only after the last pass over its keys (thirty-fifth review AB3).
    assert!(
        !records
            .iter()
            .any(|entry| entry.action == "media.purge" && entry.summary["phase"] == json!("erased")),
        "complete before the last pass: {records:?}"
    );
    site.last_pass().await;
    let records = audit_of(ctx, photo.id).await;
    assert!(
        records
            .iter()
            .any(|entry| entry.action == "media.purge" && entry.summary["phase"] == json!("erased")),
        "{records:?}"
    );
    for record in records.iter().filter(|entry| entry.action == "media.purge") {
        for kept in ["filename", "sha256", "owner", "mime"] {
            assert!(
                record.summary.get(kept).is_none(),
                "the erasure record keeps the file's {kept}: {}",
                record.summary
            );
        }
    }
    // The item still loads; its page lists no file.
    let item = ctx
        .entity_access
        .load(&site.writer, first.id, corlith_kernel::Operation::View)
        .await
        .expect("the item loads");
    let subtype = ctx
        .subtypes
        .get(&name("content"), &name("note"))
        .await
        .expect("subtype");
    let media = ctx
        .media
        .page_media(&subtype, &item.fields)
        .await
        .expect("page media");
    assert!(media.files.is_empty(), "the page shows no purged file");
    // Restoring the first revision, which names the erased file, into the item that no longer
    // does: saved, without the file.
    let restored = ctx
        .entity_access
        .revert(&site.writer, current.id, first.revision_id)
        .await
        .expect("the revision that named the erased file is restored without it");
    let media = ctx
        .media
        .page_media(&subtype, &restored.fields)
        .await
        .expect("page media");
    assert!(media.files.is_empty(), "the restored item shows no file");
    assert!(
        ctx.media
            .files()
            .references(photo.id)
            .await
            .expect("read")
            .is_empty(),
        "nothing records the erased file again"
    );
}

/// Z2 (exploit): an erasure whose store refuses to delete the bytes. Before, the row was
/// deleted and committed, the failure logged and dropped, and the audit said
/// `{"purged": true}` while the bytes stayed, recorded nowhere. Now the erasure is audited as
/// requested, with the objects not removed counted; the removal job retries them, and a second
/// record marks the erasure complete only once the store confirms them gone.
#[corlith_db::test]
async fn z2_an_erasure_the_store_refuses_is_requested_until_the_bytes_are_gone(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let purger = site
        .account(
            "eraser",
            &[
                corlith_kernel::media::MEDIA_PURGE,
                corlith_kernel::media::MEDIA_ADMINISTER,
            ],
        )
        .await;
    let photo = site.upload().await;
    let objects = stored_objects(&site, &photo).await;
    let held = Undeletable::hold(&objects[0]);
    ctx.media
        .purge(ctx, &purger, &stepped_up(&purger), photo.id)
        .await
        .expect("the erasure is asked for");
    let records = audit_of(ctx, photo.id).await;
    let completed = records
        .iter()
        .find(|entry| entry.action == "media.purge" && entry.summary["phase"] == json!("completed"))
        .expect("the purge is audited");
    assert_eq!(
        completed.summary["erasure"],
        json!("requested"),
        "the audit says the file is erased while its bytes remain: {}",
        completed.summary
    );
    assert_eq!(completed.summary["objects_pending"], json!(1));
    assert!(
        !records
            .iter()
            .any(|entry| entry.summary["phase"] == json!("erased")),
        "complete while the bytes remain"
    );
    assert!(objects[0].exists(), "the store refused");
    assert!(!objects[1].exists(), "the rendition went");
    // The store recovers; the removal job, past the retry wait, completes the erasure.
    drop(held);
    site.later(corlith_media::REMOVAL_RETRY_FIRST + Duration::from_secs(1));
    assert_eq!(
        ctx.media.remove_objects(ctx).await.expect("ran"),
        1,
        "the original is removed"
    );
    assert!(!objects[0].exists(), "the bytes are gone");
    assert!(
        !audit_of(ctx, photo.id)
            .await
            .iter()
            .any(|entry| entry.summary["phase"] == json!("erased")),
        "complete before the last pass"
    );
    site.last_pass().await;
    let erased = audit_of(ctx, photo.id)
        .await
        .into_iter()
        .find(|entry| entry.action == "media.purge" && entry.summary["phase"] == json!("erased"))
        .expect("the completion is audited");
    assert_eq!(erased.actor_kind, "system");
    assert_eq!(
        ctx.media
            .files()
            .pending_removals(photo.id)
            .await
            .expect("read"),
        0
    );
}

/// Thirty-fifth review AB9: the sweep of what writes that stopped half way left behind, through
/// the removal job. A stopped write's temporary file is removed; a sweep that fails (its
/// directory is not a directory any more) no longer fails the job, which still reports a
/// removal storage keeps refusing.
#[corlith_db::test]
async fn ab9_the_removal_job_sweeps_and_a_failing_sweep_does_not_stop_it(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let root = ctx
        .media
        .settings()
        .local_root
        .clone()
        .expect("the files directory");
    let temp = root.join(".tmp");
    let stopped = temp.join("stopped.part");
    std::fs::write(&stopped, b"partial").expect("written");
    std::fs::File::options()
        .write(true)
        .open(&stopped)
        .expect("opened")
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(7200))
        .expect("aged");
    ctx.media.remove_objects(ctx).await.expect("ran");
    assert!(
        !stopped.exists(),
        "the stopped write's file is swept by the job"
    );
    // A removal storage keeps refusing, asked for two hours ago (on the database's clock).
    ctx.db
        .execute(
            &corlith_db::sea_query::Query::insert()
                .into_table("file_removals")
                .columns([
                    "backend",
                    "storage_key",
                    "file_id",
                    "cause",
                    "attempts",
                    "requested_at",
                    "next_attempt_at",
                ])
                .values_panic([
                    "local".into(),
                    "files/zz/stuck".into(),
                    uuid::Uuid::now_v7().into(),
                    "delete".into(),
                    7_i32.into(),
                    corlith_db::Timestamp::saturating(
                        chrono::Utc::now() - chrono::TimeDelta::hours(2),
                    )
                    .into(),
                    corlith_db::Timestamp::saturating(
                        chrono::Utc::now() + chrono::TimeDelta::hours(1),
                    )
                    .into(),
                ])
                .to_owned(),
        )
        .await
        .expect("a stuck removal");
    std::fs::remove_dir_all(&temp).expect("removed");
    std::fs::write(&temp, b"not a directory").expect("written");
    let ran = ctx.media.remove_objects(ctx).await;
    std::fs::remove_file(&temp).expect("removed");
    std::fs::create_dir_all(&temp).expect("restored");
    ran.expect("a failing sweep does not fail the job");
    assert!(
        ctx.warnings
            .list()
            .iter()
            .any(|warning| warning.contains("have not been removed for over an hour")),
        "the stuck removal is still reported: {:?}",
        ctx.warnings.list()
    );
}

/// Y1: purging needs its own permission: administering files does not imply it.
#[corlith_db::test]
async fn y1_administering_files_does_not_imply_erasing_them(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let librarian = site
        .account("librarian", &[corlith_kernel::media::MEDIA_ADMINISTER])
        .await;
    let file = site.upload().await;
    assert!(matches!(
        ctx.media
            .purge(ctx, &librarian, &stepped_up(&librarian), file.id)
            .await,
        Err(corlith_core::Error::AccessDenied(_))
    ));
    assert!(
        corlith_kernel::media::TRUSTED_ROLES_ONLY.contains(&corlith_kernel::media::MEDIA_PURGE),
        "never granted to visitors or every signed-in account"
    );
}

// ---------------------------------------------------------------------------------------
// Thirty-second review Y2 and Y3: passes only add; a save records in its own transaction
// ---------------------------------------------------------------------------------------

/// Y2 (exploit): the reading of configuration before a collection is held after it has
/// decided what to read; meanwhile an administrator changes the logo document from one file to
/// another, which the write records. The pass then goes on. Before, it replaced the document's
/// rows with what its earlier reading named, releasing the new file, which the next collection
/// past the grace period deleted although the document names it. The pass adds only, from what
/// it reads locked: the new file's use survives.
#[corlith_db::test]
async fn y2_a_use_recorded_during_a_pass_survives_it(db: Db) {
    use corlith_kernel::file_uses::PassPoint;
    use std::sync::atomic::{AtomicBool, Ordering};
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let old = site.upload().await;
    let new = site.upload().await;
    ctx.config
        .set("example.logo", &json!({ "logo": old.id }))
        .await
        .expect("the document names the old file");
    let held = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let first = Arc::new(AtomicBool::new(true));
    {
        let (held, release, first) = (Arc::clone(&held), Arc::clone(&release), Arc::clone(&first));
        ctx.media.uses().pause_passes_at(Arc::new(move |point| {
            let (held, release) = (Arc::clone(&held), Arc::clone(&release));
            let hold = point == PassPoint::Configuration && first.swap(false, Ordering::SeqCst);
            Box::pin(async move {
                if hold {
                    held.notify_one();
                    release.notified().await;
                }
            })
        }));
    }
    let pass = {
        let ctx = ctx.clone();
        tokio::spawn(async move { corlith_kernel::file_uses::collect(&ctx).await })
    };
    reached(&held).await;
    ctx.config
        .set("example.logo", &json!({ "logo": new.id }))
        .await
        .expect("the document names the new file");
    release.notify_one();
    pass.await.expect("joined").expect("the pass ran");
    assert!(
        !ctx.media
            .files()
            .references(new.id)
            .await
            .expect("read")
            .is_empty(),
        "the use the write recorded during the pass is gone"
    );
    site.collect_recorded_only().await;
    site.assert_kept(&new, "the file the document names now")
        .await;
    // Thirty-third review ("Tests"): a pass adds, never replaces. A writer recorded a use the
    // pass cannot read from the stored value — as one on another instance does for text in a
    // format only it knows how to render. A replacing pass would drop it; an adding pass keeps
    // it.
    let rendered = site.upload().await;
    let mut tx = ctx.db.begin_write().await.expect("tx");
    ctx.media
        .files()
        .keep_held_in(
            &mut tx,
            &corlith_entity::config_holder("example.logo"),
            &[rendered.id],
            corlith_media::KEPT,
        )
        .await
        .expect("recorded");
    tx.commit().await.expect("committed");
    site.collect().await;
    assert!(
        !ctx.media
            .files()
            .references(rendered.id)
            .await
            .expect("read")
            .is_empty(),
        "the pass replaced what the writer recorded with what it could read"
    );
    site.assert_kept(&rendered, "a use only the writer could read")
        .await;
}

/// Y3 (exploit): what an item names was recorded after the save committed, by a handler whose
/// failure was only logged: the item showed a file nothing recorded, collected after the grace
/// period. Recording is part of the save's own transaction now: when it fails, the save fails
/// and nothing of it is stored.
#[corlith_db::test]
async fn y3_a_save_that_cannot_record_what_it_names_is_not_made(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let file = site.upload().await;
    let note = site
        .note(json!({ "body": text("rich", "<p>None.</p>") }))
        .await;
    ctx.media.uses().fail_next();
    let failed = ctx
        .entity_access
        .update(
            &site.writer,
            note.id,
            note.revision_id,
            edit(json!({ "cover": { "file_id": file.id, "alt": "Grey" } })),
        )
        .await;
    assert!(
        failed.is_err(),
        "the save stands although nothing was recorded"
    );
    let stored = ctx.entities.get_raw(note.id).await.expect("stored");
    assert_eq!(
        stored.revision_id, note.revision_id,
        "nothing of the save is stored"
    );
    // A save that records does both, in one transaction: the row exists right after it.
    let saved = ctx
        .entity_access
        .update(
            &site.writer,
            note.id,
            note.revision_id,
            edit(json!({ "cover": { "file_id": file.id, "alt": "Grey" } })),
        )
        .await
        .expect("saved");
    let references = ctx.media.files().references(file.id).await.expect("read");
    assert!(
        references
            .iter()
            .any(|reference| reference.entity_id == saved.id && reference.shows()),
        "{references:?}"
    );
}

/// Y5 (exploit): addresses that reach a file without starting with `/files/` — relative, under
/// a base path, percent-encoded, a `srcset` candidate, a Markdown reference link, a key/value
/// entry's CSS `url()` — kept nothing, and the file was collected. Each keeps its file now.
#[corlith_db::test]
async fn y5_a_file_any_address_reaches_is_kept(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let relative = site.upload().await;
    let based = site.upload().await;
    let encoded = site.upload().await;
    let srcset = site.upload().await;
    let reference = site.upload().await;
    let styled = site.upload().await;
    let encoded_id = format!(
        "%{:02X}{}",
        encoded.id.to_string().as_bytes()[0],
        &encoded.id.to_string()[1..]
    );
    site.note(json!({
        "body": text("rich", &format!(
            "<p><a href=\"../../files/{}\">a</a> <a href=\"https://example.org/site/files/{}\">b</a> \
             <a href=\"/files/{encoded_id}\">c</a> <img srcset=\"x.png 1x, /files/{} 2x\" alt=\"\"></p>",
            relative.id, based.id, srcset.id
        )),
    }))
    .await;
    site.note(json!({
        "body": text("markdown", &format!("See [the leaflet][1].\n\n[1]: /files/{}", reference.id)),
    }))
    .await;
    ctx.kv
        .namespace(name("plugin_banner"))
        .set(
            "style",
            &json!(format!("background: url('/files/{}')", styled.id)),
        )
        .await
        .expect("entry");
    site.collect().await;
    for (file, shape) in [
        (&relative, "a relative link"),
        (&based, "a base path"),
        (&encoded, "a percent-encoded id"),
        (&srcset, "a srcset candidate"),
        (&reference, "a Markdown reference link"),
        (&styled, "a CSS url()"),
    ] {
        site.assert_kept(file, shape).await;
    }
}

/// Fifty-third review AT1: markup that would make far more elements than its length allows is not
/// parsed. A file it names keeps its use, also if only a browser's decoding shows the address.
#[corlith_db::test]
async fn at1_a_file_named_in_markup_too_large_to_parse_is_kept(db: Db) {
    let site = Site::new(db).await;
    let file = site.upload().await;
    let unnamed = site.upload().await;
    let encoded: String = file
        .id
        .to_string()
        .bytes()
        .map(|byte| format!("&#{byte};"))
        .collect();
    let open: String = (0..250).map(|i| format!("<b c{i}>")).collect();
    let markup = format!(
        "<img src=\"/files/{encoded}\"><p>{open}{}",
        "<p>x".repeat(1_990)
    );
    assert!(corlith_text::urls_in(&markup).is_err());
    site.ctx()
        .kv
        .namespace(name("plugin_banner"))
        .set("markup", &json!(markup))
        .await
        .expect("entry");
    site.collect().await;
    site.assert_kept(&file, "markup too large to parse").await;
    site.assert_collected(&unnamed, "a file nothing names")
        .await;
}

/// Fifty-fourth review AU1, AU2 (exploit): the second of two bare ids on two lines, and an id
/// with a tab inside a percent escape, were not read from a key/value entry.
#[corlith_db::test]
async fn au1_au2_ids_beside_and_across_line_breaks_are_kept(db: Db) {
    let site = Site::new(db).await;
    let (first, second, broken, hyphen) = (
        site.upload().await,
        site.upload().await,
        site.upload().await,
        site.upload().await,
    );
    let id = broken.id.to_string();
    let digit = format!("{:02x}", id.as_bytes()[0]);
    let entries = site.ctx().kv.namespace(name("plugin_banner"));
    for (key, value) in [
        (
            "list",
            format!("{}\n{}", first.id.simple(), second.id.simple()),
        ),
        (
            "markup",
            format!(
                "<img src=\"/files/%{}&#9;{}{}\">",
                &digit[..1],
                &digit[1..],
                &id[1..]
            ),
        ),
        // A version 7 id starts with `0`, whose escape ends in `0`: with the tab dropped, the id
        // above stands there as written. Not so behind the escape of a hyphen (fifty-seventh
        // review AX2).
        (
            "hyphen",
            format!(
                "<img src=\"/files/{}\">",
                hyphen.id.to_string().replacen('-', "%2&#9;D", 1)
            ),
        ),
    ] {
        entries.set(key, &json!(value)).await.expect("entry");
    }
    site.collect().await;
    site.assert_kept(&first, "the first id of a list").await;
    site.assert_kept(&second, "the second id of a list").await;
    site.assert_kept(&broken, "a tab inside an escape").await;
    site.assert_kept(&hyphen, "a tab inside the escape of a hyphen")
        .await;
}

/// Fifty-fourth review AU3: a site recorded by the released version 2 is read again. Its record
/// lacks what that version did not read: here an address spelled with character references in
/// markup that is not parsed, in an item, which no later pass before a collection reads. Raise
/// `USES_VERSION` whenever a value names more than before.
#[corlith_db::test]
async fn au3_a_site_recorded_at_version_2_is_recorded_again(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let file = site.upload().await;
    let note = site
        .note(json!({ "body": text("rich", "<p>Text.</p>") }))
        .await;
    let spelled: String = file
        .id
        .to_string()
        .bytes()
        .map(|byte| format!("&#{byte};"))
        .collect();
    let open: String = (0..250).map(|i| format!("<b c{i}>")).collect();
    let markup = format!(
        "<img src=\"/files/{spelled}\"><p>{open}{}",
        "<p>x".repeat(1_990)
    );
    assert!(corlith_text::urls_in(&markup).is_err());
    // Stored without a record of what it names, as the older version stored it.
    site.store_unrecorded(note.id, json!({ "body": text("rich", &markup) }))
        .await;
    ctx.kv
        .namespace(name("media"))
        .set("file_uses_recorded", &json!(2))
        .await
        .expect("marked by version 2");
    site.collect().await;
    site.assert_kept(&file, "an item version 2 did not read in full")
        .await;
    let marked = corlith_kernel::file_uses::recorded_version(ctx)
        .await
        .expect("read");
    assert!(marked > 2, "marked {marked}");
}

/// Fifty-fourth review AU6: why `urls_in` reads markup within the ceiling and not within the
/// default limits. Only the parser tells where an unquoted value ends, so it finds an address the
/// search of the text misses: the line break inside the value is dropped, the one behind it ends
/// the value. Fifty elements deep, the default limits would refuse the markup.
#[corlith_db::test]
async fn au6_an_address_only_the_parser_finds_is_kept_in_deep_markup(db: Db) {
    let site = Site::new(db).await;
    let file = site.upload().await;
    let id = file.id.simple().to_string();
    let markup = format!(
        "{}<a href=/files/{}&#10;{}\nabbr=x>x</a>",
        "<div>".repeat(60),
        &id[..9],
        &id[9..]
    );
    let mut found = BTreeSet::new();
    corlith_media::ids_in(&markup, &mut found);
    assert!(found.is_empty(), "the search of the text finds it now");
    site.ctx()
        .kv
        .namespace(name("plugin_banner"))
        .set("markup", &json!(markup))
        .await
        .expect("entry");
    site.collect().await;
    site.assert_kept(&file, "an address only the parser finds")
        .await;
}

/// Fifty-fourth review AU9 (exploit): an address broken up by Markdown escapes was found only in
/// what the format renders at the save. A text whose format shows no images then, or refuses the
/// text, named nothing, and showed a missing image once the format was widened.
#[corlith_db::test]
async fn au9_a_file_is_kept_while_its_texts_format_does_not_show_it(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let operator = Actor::testing_operator();
    let whole = corlith_text::TextFormat::markdown().expect("built in");
    let body = |file: &FileRecord| {
        let address = format!("/files/{}", file.id.to_string().replace('-', "\\-"));
        text("markdown", &format!("![A leaflet]({address})"))
    };
    let (dropped, refused) = (site.upload().await, site.upload().await);

    // An ordinary save, in a format that shows no images yet.
    let mut without_images = whole.clone();
    without_images.policy.elements.remove("img");
    corlith_kernel::text::save_format(ctx, &operator, without_images)
        .await
        .expect("narrowed");
    site.note(json!({ "body": body(&dropped) })).await;
    // Stored by an older version, and longer than the format allows by now.
    let mut short = whole.clone();
    short.limits.max_input_bytes = 16;
    corlith_kernel::text::save_format(ctx, &operator, short)
        .await
        .expect("narrowed");
    let note = site.note(json!({})).await;
    site.store_unrecorded(note.id, json!({ "body": body(&refused) }))
        .await;
    ctx.kv
        .namespace(name("media"))
        .delete("file_uses_recorded")
        .await
        .expect("unmarked");
    site.collect().await;
    site.assert_kept(&dropped, "an image the format drops")
        .await;
    site.assert_kept(&refused, "a text the format refuses")
        .await;

    corlith_kernel::text::save_format(ctx, &operator, whole)
        .await
        .expect("widened");
    for file in [&dropped, &refused] {
        let shown = ctx
            .text
            .render(&serde_json::from_value(body(file)).expect("formatted text"))
            .await;
        assert!(
            shown.as_str().contains(&file.id.to_string()),
            "{}",
            shown.as_str()
        );
    }
}

/// Fifty-seventh review AX1 (exploit): an address that goes on in the next line of a Markdown
/// quote or list item is one only as rendered. A text whose format shows no images at the save
/// named nothing, its file was collected, and the text showed a missing image later.
#[corlith_db::test]
async fn ax1_an_address_continued_in_a_quote_or_list_is_kept_while_not_shown(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let operator = Actor::testing_operator();
    let mut whole = corlith_text::TextFormat::markdown().expect("built in");
    whole.filters[0] = corlith_text::FilterConfig::Markdown {
        raw_html: corlith_text::RawHtml::Sanitise,
        tables: true,
        strikethrough: true,
    };
    let mut without_images = whole.clone();
    without_images.policy.elements.remove("img");
    corlith_kernel::text::save_format(ctx, &operator, without_images)
        .await
        .expect("no images yet");
    let mut stored = Vec::new();
    for (shape, first, next) in [
        ("a quote", "> ", "> "),
        ("a quote in a quote", "> > ", "> > "),
        ("a list item", "- ", "  "),
        ("a numbered item", "1. ", "   "),
    ] {
        let file = site.upload().await;
        let id = file.id.to_string();
        let body = text(
            "markdown",
            &format!(
                "{first}<img src=\"/files/{}\n{next}{}\">",
                &id[..30],
                &id[30..]
            ),
        );
        site.note(json!({ "body": body.clone() })).await;
        stored.push((shape, file, body));
    }
    site.collect().await;
    corlith_kernel::text::save_format(ctx, &operator, whole)
        .await
        .expect("widened");
    for (shape, file, body) in &stored {
        site.assert_kept(file, shape).await;
        let shown = ctx
            .text
            .render(&serde_json::from_value(body.clone()).expect("formatted text"))
            .await;
        assert!(
            shape_shows(shown.as_str(), file),
            "{shape}: {}",
            shown.as_str()
        );
    }
}

/// Whether `html` holds an address of `file`, read as a browser reads it.
fn shape_shows(html: &str, file: &FileRecord) -> bool {
    let mut found = BTreeSet::new();
    for url in corlith_text::urls_in(html).expect("read") {
        corlith_media::ids_in(&url, &mut found);
    }
    found.contains(&file.id)
}

/// A text that names `file` only as rendered: a bare address with an end tag of nothing in it,
/// which the parser drops before the address becomes a link.
fn split_by_a_tag(file: &FileRecord) -> Value {
    let id = file.id.to_string();
    let markup = format!(
        "See http://example.org/files/{}</b>{} now.",
        &id[..30],
        &id[30..]
    );
    let mut found = BTreeSet::new();
    corlith_media::ids_in(&markup, &mut found);
    for url in corlith_text::urls_in(&markup).expect("read") {
        corlith_media::ids_in(&url, &mut found);
    }
    assert!(found.is_empty(), "the text alone shows the address now");
    text("rich", &markup)
}

/// The rich format, with links or without.
fn rich(links: bool) -> corlith_text::TextFormat {
    let mut format = corlith_text::TextFormat::rich().expect("built in");
    if !links {
        format.policy.elements.remove("a");
    }
    format
}

const HOUR: u64 = 3_600_000;
const DAY: u64 = 24 * HOUR;

/// A note saved `ago` milliseconds ago, by its revision's id and by the database's clock: one from
/// more than an hour before the items were read is not read again as a late save.
async fn note_from(site: &Site, ago: u64, fields: Value) -> corlith_entity::Entity {
    let id = uuid::Uuid::now_v7().as_u128() - (u128::from(ago) << 80);
    let note =
        corlith_entity::with_next_revision_id(uuid::Uuid::from_u128(id), site.note(fields)).await;
    recorded_at(site, note.revision_id, -i64::try_from(ago).expect("a time")).await;
    note
}

/// The database recorded `revision` `from_now` milliseconds from now.
async fn recorded_at(site: &Site, revision: uuid::Uuid, from_now: i64) {
    use corlith_db::sea_query::{Expr, Query};
    let at = chrono::Utc::now() + chrono::TimeDelta::milliseconds(from_now);
    site.ctx()
        .db
        .execute(
            &Query::update()
                .table("entity_revisions")
                .value("recorded_at", corlith_db::Timestamp::saturating(at))
                .and_where(Expr::col("id").eq(revision))
                .to_owned(),
        )
        .await
        .expect("recorded then");
}

async fn formats_warning(ctx: &AppContext) -> bool {
    corlith_kernel::warnings::standing(ctx)
        .await
        .iter()
        .any(|warning| warning.contains("text formats have changed"))
}

/// The items were read, a day after their notes were written, with the formats as they are.
async fn read_with_these_formats(site: &Site) {
    corlith_kernel::file_uses::record_existing(site.ctx())
        .await
        .expect("recorded");
}

async fn store_format(site: &Site, format: corlith_text::TextFormat) {
    corlith_kernel::text::save_format(site.ctx(), &Actor::testing_operator(), format)
        .await
        .expect("a format");
}

/// Fifty-seventh review AX1 (exploit): what a text names was read with the formats as they were
/// at its save and never again. Here the format shows links only later, and the file the text
/// links to by then was collected. A change of a format holds collection until the items have
/// been read again, which the next run does first.
#[corlith_db::test]
async fn ax1_a_format_change_has_the_items_read_again(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    let (shown, garbage) = (site.upload().await, site.upload().await);
    let note = note_from(&site, DAY, json!({ "body": split_by_a_tag(&shown) })).await;
    read_with_these_formats(&site).await;
    store_format(&site, rich(true)).await;
    // While the item cannot be read again, nothing is collected.
    ctx.media
        .uses()
        .fail_recording_of(Some(format!("item {}", note.id)));
    site.collect_recorded_only().await;
    site.assert_kept(&garbage, "the collector alone, after a format change")
        .await;
    site.collect().await;
    site.assert_kept(&garbage, "a run that cannot read the item")
        .await;
    ctx.media.uses().fail_recording_of(None);
    site.collect().await;
    site.assert_kept(&shown, "a link the format shows by now")
        .await;
    let html = ctx
        .text
        .render(&serde_json::from_value(note.fields["body"].clone()).expect("formatted text"))
        .await;
    assert!(shape_shows(html.as_str(), &shown), "{}", html.as_str());
    // The same run collects: a change of format postpones nothing by itself.
    site.assert_collected(&garbage, "a file nothing names")
        .await;
}

/// A plugin's record `one` in the collection `things`, holding `value`, written as the plugin does.
async fn plugin_record(site: &Site, value: Value) {
    corlith_kernel::plugin_records::service_of(site.ctx())
        .put(
            &name("shop"),
            "things",
            &corlith_plugin::records::Collection::default(),
            "one",
            value,
            None,
        )
        .await
        .expect("a record");
}

/// What text in a plugin's record names depends on its format as well. Without a reading of the
/// records after a change, the file a record shows by now was collected.
#[corlith_db::test]
async fn a_format_change_has_plugins_records_read_again(db: Db) {
    let site = Site::new(db.clone()).await;
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    // The site's own instance does not look for a change when a plugin writes.
    let narrow = outdated_instance(&db).await;
    let (shown, garbage) = (site.upload().await, site.upload().await);
    plugin_record_at(
        narrow.context(),
        "one",
        json!({ "about": split_by_a_tag(&shown) }),
    )
    .await;
    read_with_these_formats(&site).await;
    assert_eq!(
        ctx.media.files().references(shown.id).await.expect("read"),
        [],
        "the file is known to be in use before the change: this test shows nothing"
    );
    store_format(&site, rich(true)).await;
    let place = "plugin_record:shop:things:one".to_owned();
    ctx.media.uses().fail_recording_of(Some(place.clone()));
    site.collect().await;
    site.assert_kept(&garbage, "a run that cannot read the record")
        .await;
    let failed = corlith_kernel::file_uses::unreadable(ctx).await;
    assert_eq!(failed.expect("read").listed, [place]);
    ctx.media.uses().fail_recording_of(None);
    site.collect().await;
    site.assert_kept(&shown, "a link the format of a plugin's text shows by now")
        .await;
    site.assert_collected(&garbage, "a file nothing names")
        .await;
    // Its removal lets go of what was only found later.
    corlith_kernel::plugin_records::service_of(ctx)
        .delete(&name("shop"), "things", "one", None)
        .await
        .expect("deleted");
    site.collect().await;
    site.assert_collected(&shown, "a file only a deleted record named")
        .await;
}

/// Another instance on the site's database that does not notice a change of a format.
async fn outdated_instance(db: &Db) -> App {
    let app = AppBuilder::testing(db.clone())
        .clock(ManualClock::fixed())
        .settings(|settings| settings.cache.sync_interval_ms = 600_000)
        .build()
        .await
        .expect("builds");
    app.context().text.formats().await.expect("read");
    app
}

/// `value` as the record `id` of a plugin, written on the instance of `ctx`.
async fn plugin_record_at(ctx: &AppContext, id: &str, value: Value) {
    corlith_kernel::plugin_records::service_of(ctx)
        .put(
            &name("shop"),
            "things",
            &corlith_plugin::records::Collection::default(),
            id,
            value,
            None,
        )
        .await
        .expect("a record");
}

/// A plugin's record is a late save like any other: one an instance writes with formats that are
/// out of date is read again before each collection, however long after the change it is. It was
/// read again only when a format changed, and the file it shows was collected.
#[corlith_db::test]
async fn a_plugins_record_saved_with_outdated_formats_is_read_again(db: Db) {
    let site = Site::new(db.clone()).await;
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    // One for each: its own writes make an instance look.
    let behind = [outdated_instance(&db).await, outdated_instance(&db).await];
    store_format(&site, rich(true)).await;
    site.collect().await;
    for app in &behind {
        let shown = site.upload().await;
        // The same record both times: what counts is that it was written again.
        plugin_record_at(
            app.context(),
            "one",
            json!({ "about": split_by_a_tag(&shown) }),
        )
        .await;
        assert!(
            ctx.media
                .files()
                .references(shown.id)
                .await
                .expect("read")
                .is_empty(),
            "the instance knows the change by now: this test shows nothing"
        );
        let garbage = site.upload().await;
        site.collect().await;
        site.assert_kept(&shown, "a record saved with outdated formats")
            .await;
        site.assert_collected(&garbage, "a file nothing names")
            .await;
    }
}

/// A record that cannot be read is not passed by, also when others are written behind it, and is
/// read once it can be.
#[corlith_db::test]
async fn a_plugins_record_that_fails_is_not_passed_over(db: Db) {
    let site = Site::new(db.clone()).await;
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    let behind = outdated_instance(&db).await;
    store_format(&site, rich(true)).await;
    site.collect().await;
    let (shown, garbage) = (site.upload().await, site.upload().await);
    plugin_record_at(
        behind.context(),
        "one",
        json!({ "about": split_by_a_tag(&shown) }),
    )
    .await;
    // More than one transaction reads.
    for n in 0..250 {
        plugin_record_at(ctx, &format!("later-{n}"), json!({ "n": n })).await;
    }
    let place = "plugin_record:shop:things:one".to_owned();
    ctx.media.uses().fail_recording_of(Some(place.clone()));
    for _ in 0..2 {
        site.collect().await;
        site.assert_kept(&garbage, "a run that cannot read a record")
            .await;
        let failed = corlith_kernel::file_uses::unreadable(ctx).await;
        assert_eq!(failed.expect("read").listed, std::slice::from_ref(&place));
    }
    ctx.media.uses().fail_recording_of(None);
    site.collect().await;
    site.assert_kept(&shown, "a record that failed").await;
    site.assert_collected(&garbage, "a file nothing names")
        .await;
}

/// A plugin that is removed and installed again counts its writes from the start: none of its new
/// records is taken for one that was read.
#[corlith_db::test]
async fn a_plugin_installed_again_has_its_records_read(db: Db) {
    use corlith_db::sea_query::Query;
    let site = Site::new(db.clone()).await;
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    let behind = outdated_instance(&db).await;
    store_format(&site, rich(true)).await;
    for n in 0..3 {
        plugin_record_at(ctx, &format!("old-{n}"), json!({ "n": n })).await;
    }
    site.collect().await;
    for table in ["plugin_records", "plugin_record_stores"] {
        ctx.db
            .execute(&Query::delete().from_table(table).to_owned())
            .await
            .expect("removed");
    }
    let (shown, garbage) = (site.upload().await, site.upload().await);
    plugin_record_at(
        behind.context(),
        "one",
        json!({ "about": split_by_a_tag(&shown) }),
    )
    .await;
    site.collect().await;
    site.assert_kept(&shown, "a record of a plugin installed again")
        .await;
    site.assert_collected(&garbage, "a file nothing names")
        .await;
}

/// A plugin that writes all the time does not keep the reading of its records from ending.
#[corlith_db::test]
async fn a_plugin_that_writes_all_the_time_does_not_hold_collection(db: Db) {
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    let site = Arc::new(Site::new(db).await);
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    plugin_record_at(ctx, "0000", json!({ "n": 0 })).await;
    store_format(&site, rich(true)).await;
    let garbage = site.upload().await;
    // At each transaction one more record, behind the last in every order; an end for the test.
    let written = Arc::new(AtomicU32::new(0));
    {
        let (site, written) = (Arc::downgrade(&site), Arc::clone(&written));
        ctx.media.uses().pause_passes_at(Arc::new(move |point| {
            let site = site
                .upgrade()
                .filter(|_| point == corlith_kernel::file_uses::PassPoint::GaveWay);
            let written = Arc::clone(&written);
            Box::pin(async move {
                if let Some(site) = site {
                    let n = written.fetch_add(1, SeqCst) + 1;
                    if n <= 60 {
                        plugin_record_at(site.ctx(), &format!("{n:04}"), json!({ "n": n })).await;
                    }
                }
            })
        }));
    }
    site.collect().await;
    let written = written.load(SeqCst);
    assert!(
        (1..40).contains(&written),
        "the reading went on for {written} transactions"
    );
    site.assert_collected(&garbage, "a file nothing names")
        .await;
}

/// A record deleted while a pass reads it, at whichever moment, leaves nothing behind that would keep
/// its file forever: also where each place is recorded by itself, because one beside it fails.
#[corlith_db::test]
async fn a_plugins_record_deleted_while_it_is_read_holds_nothing(db: Db) {
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    let site = Arc::new(Site::new(db).await);
    let ctx = site.ctx();
    let failing = site.upload().await;
    // The transactions of a run so far, and the one before which the record goes.
    let (count, at) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
    {
        let (site, count, at) = (Arc::downgrade(&site), Arc::clone(&count), Arc::clone(&at));
        ctx.media.uses().pause_passes_at(Arc::new(move |point| {
            let site = site.upgrade().filter(|_| {
                point == corlith_kernel::file_uses::PassPoint::GaveWay
                    && count.fetch_add(1, SeqCst) + 1 == at.load(SeqCst)
            });
            Box::pin(async move {
                if let Some(site) = site {
                    corlith_kernel::plugin_records::service_of(site.ctx())
                        .delete(&name("shop"), "things", "goes", None)
                        .await
                        .expect("deleted");
                }
            })
        }));
    }
    ctx.media
        .uses()
        .fail_recording_of(Some("plugin_record:shop:things:stays".to_owned()));
    for turn in 1.. {
        let file = site.upload().await;
        plugin_record_at(ctx, "goes", json!({ "picture": file.id })).await;
        plugin_record_at(ctx, "stays", json!({ "picture": failing.id })).await;
        count.store(0, SeqCst);
        at.store(turn, SeqCst);
        site.collect().await;
        if count.load(SeqCst) < turn {
            assert!(turn > 4, "the record was not deleted between its readings");
            break;
        }
        let held = ctx.media.files().references(file.id).await.expect("read");
        assert_eq!(held, [], "deleted before transaction {turn}");
    }
}

/// More records of a plugin than one transaction reads, and `then` once, between the first of those
/// that read them and the next.
async fn between_two_readings_of_records<F>(
    site: &Arc<Site>,
    then: impl Fn() -> F + Send + Sync + 'static,
) where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    use corlith_db::sea_query::{Expr, Query};
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    let ctx = site.ctx();
    for n in 0..250 {
        plugin_record_at(ctx, &format!("{n:04}"), json!({ "n": n })).await;
    }
    let (site, then) = (Arc::downgrade(site), Arc::new(then));
    let done = Arc::new(AtomicBool::new(false));
    ctx.media.uses().pause_passes_at(Arc::new(move |point| {
        let site = site
            .upgrade()
            .filter(|_| point == corlith_kernel::file_uses::PassPoint::GaveWay);
        let (then, done) = (Arc::clone(&then), Arc::clone(&done));
        Box::pin(async move {
            let Some(site) = site.filter(|_| !done.load(SeqCst)) else {
                return;
            };
            let begun: Option<(String,)> = site
                .ctx()
                .db
                .fetch_optional(
                    &Query::select()
                        .column("plugin")
                        .from("plugin_record_stores")
                        .and_where(Expr::col("names_read").gt(0_i64))
                        .and_where(Expr::col("names_read").lt(Expr::col("writes")))
                        .to_owned(),
                )
                .await
                .expect("read");
            if begun.is_some() && !done.swap(true, SeqCst) {
                then().await;
            }
        })
    }));
}

/// What is saved with outdated formats while plugins' records are read, however long that takes, is
/// read before the same run deletes: an item, and a record while the items' saves are read.
#[corlith_db::test]
async fn a_save_while_plugins_records_are_read_is_read_too(db: Db) {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    let site = Arc::new(Site::new(db.clone()).await);
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    let behind = Arc::new([outdated_instance(&db).await, outdated_instance(&db).await]);
    store_format(&site, rich(true)).await;
    site.collect().await;
    let (item, record, garbage) = (
        site.upload().await,
        site.upload().await,
        site.upload().await,
    );
    let saved = Arc::new(AtomicBool::new(false));
    {
        let (behind, saved) = (Arc::clone(&behind), Arc::clone(&saved));
        let (weak, item, record) = (
            Arc::downgrade(&site),
            split_by_a_tag(&item),
            split_by_a_tag(&record),
        );
        between_two_readings_of_records(&site, move || {
            let (behind, saved) = (Arc::clone(&behind), Arc::clone(&saved));
            let (weak, item, record) = (weak.clone(), item.clone(), record.clone());
            async move {
                let site = weak.upgrade().expect("the site");
                behind[0]
                    .context()
                    .entity_access
                    .create(
                        &site.writer,
                        name("content"),
                        name("note"),
                        edit(json!({ "body": item })),
                    )
                    .await
                    .expect("saved");
                plugin_record_at(behind[1].context(), "zzzz", json!({ "about": record })).await;
                saved.store(true, SeqCst);
            }
        })
        .await;
    }
    site.collect().await;
    assert!(saved.load(SeqCst), "nothing was saved meanwhile");
    assert_eq!(
        ctx.media
            .files()
            .references(item.id)
            .await
            .expect("read")
            .len(),
        2,
        "the item's own values and its revision"
    );
    site.assert_kept(&item, "an item saved while records were read")
        .await;
    site.assert_kept(&record, "a record saved behind the reading")
        .await;
    site.assert_collected(&garbage, "a file nothing names")
        .await;
}

/// A plugin removed and installed again while its records are read: its numbers count other records
/// by then, and none of those is taken for one that was read.
#[corlith_db::test]
async fn a_plugin_installed_again_while_its_records_are_read_is_read_again(db: Db) {
    use corlith_db::sea_query::Query;
    let site = Arc::new(Site::new(db.clone()).await);
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    let behind = Arc::new(outdated_instance(&db).await);
    store_format(&site, rich(true)).await;
    site.collect().await;
    let (shown, garbage) = (site.upload().await, site.upload().await);
    let text = split_by_a_tag(&shown);
    between_two_readings_of_records(&site, move || {
        let (behind, text) = (Arc::clone(&behind), text.clone());
        async move {
            for table in ["plugin_records", "plugin_record_stores"] {
                let delete = Query::delete().from_table(table).to_owned();
                let db = &behind.context().db;
                db.execute(&delete).await.expect("removed");
            }
            plugin_record_at(behind.context(), "one", json!({ "about": text })).await;
        }
    })
    .await;
    site.clock.advance(PAST_GRACE);
    corlith_kernel::file_uses::collect(ctx)
        .await
        .expect_err("a run that lost its place ends");
    site.assert_kept(&garbage, "a run that lost its place")
        .await;
    site.collect().await;
    site.assert_kept(&shown, "a record of the plugin installed again")
        .await;
    site.assert_collected(&garbage, "a file nothing names")
        .await;
}

/// All a plugin had goes, as its removal takes it.
async fn remove_plugins_records(ctx: &AppContext) {
    use corlith_db::sea_query::Query;
    for table in ["plugin_records", "plugin_record_stores"] {
        let delete = Query::delete().from_table(table).to_owned();
        ctx.db.execute(&delete).await.expect("removed");
    }
}

/// Sixty-seventh review BH1 (exploit): a plugin removed and installed again while its records are
/// read, and read by another run before the first goes on. The first stored its old number over the
/// new count of writes, and what the plugin wrote until it came to that number was not read.
#[corlith_db::test]
async fn bh1_a_number_of_a_plugins_earlier_life_is_not_kept(db: Db) {
    let site = Arc::new(Site::new(db.clone()).await);
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    let behind = outdated_instance(&db).await;
    store_format(&site, rich(true)).await;
    let weak = Arc::downgrade(&site);
    between_two_readings_of_records(&site, move || {
        let site = weak.upgrade().expect("the site");
        async move {
            remove_plugins_records(site.ctx()).await;
            plugin_record_at(site.ctx(), "new", json!({ "n": 1 })).await;
            corlith_kernel::file_uses::collect(site.ctx())
                .await
                .expect("a whole run");
        }
    })
    .await;
    let ended = corlith_kernel::file_uses::collect(ctx).await;
    let (shown, garbage) = (site.upload().await, site.upload().await);
    plugin_record_at(
        behind.context(),
        "one",
        json!({ "about": split_by_a_tag(&shown) }),
    )
    .await;
    site.collect().await;
    site.assert_kept(&shown, "a record of the plugin installed again")
        .await;
    site.assert_collected(&garbage, "a file nothing names")
        .await;
    ended.expect_err("a run that lost its place ends");
}

/// BH1, where the new life has as many writes as the run was to read: only the row's identity tells
/// that the numbers count other records.
#[corlith_db::test]
async fn bh1_an_earlier_life_ends_a_run_whatever_was_written_since(db: Db) {
    let site = Arc::new(Site::new(db.clone()).await);
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    let behind = Arc::new(outdated_instance(&db).await);
    store_format(&site, rich(true)).await;
    let shown = site.upload().await;
    let (weak, text) = (Arc::downgrade(&site), split_by_a_tag(&shown));
    between_two_readings_of_records(&site, move || {
        let site = weak.upgrade().expect("the site");
        let (behind, text) = (Arc::clone(&behind), text.clone());
        async move {
            remove_plugins_records(site.ctx()).await;
            plugin_record_at(site.ctx(), "new", json!({ "n": 1 })).await;
            corlith_kernel::file_uses::collect(site.ctx())
                .await
                .expect("a whole run");
            plugin_record_at(behind.context(), "one", json!({ "about": text })).await;
            for n in 0..250 {
                plugin_record_at(site.ctx(), &format!("{n:04}"), json!({ "n": n })).await;
            }
        }
    })
    .await;
    let ended = corlith_kernel::file_uses::collect(ctx).await;
    site.collect().await;
    site.assert_kept(&shown, "a record of the plugin installed again")
        .await;
    ended.expect_err("a run that lost its place ends");
}

/// BH1, where the first batch was rolled back and its records are recorded one by one: the run has
/// stored no number yet. Nor is anything recorded for a record of the new life that has the place and
/// the number of one that was read: it would keep the file for good.
#[corlith_db::test]
async fn bh1_an_earlier_life_ends_a_run_that_stored_no_number_yet(db: Db) {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    let site = Arc::new(Site::new(db.clone()).await);
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    let behind = outdated_instance(&db).await;
    store_format(&site, rich(true)).await;
    let (first, second) = (site.upload().await, site.upload().await);
    for n in 0..250 {
        let value = match n {
            0 => json!({ "picture": first.id }),
            1 => json!({ "picture": second.id }),
            _ => json!({ "n": n }),
        };
        plugin_record_at(ctx, &format!("{n:04}"), value).await;
    }
    forget_uses(&site).await;
    // The first batch fails at its second record, and only as a whole.
    ctx.media
        .uses()
        .fail_recording_of(Some("plugin_record:shop:things:0001".to_owned()));
    let done = Arc::new(AtomicBool::new(false));
    {
        let (site, done, first) = (Arc::downgrade(&site), Arc::clone(&done), first.id);
        ctx.media.uses().pause_passes_at(Arc::new(move |point| {
            let site = site
                .upgrade()
                .filter(|_| point == corlith_kernel::file_uses::PassPoint::GaveWay);
            let done = Arc::clone(&done);
            Box::pin(async move {
                let Some(site) = site.filter(|_| !done.load(SeqCst)) else {
                    return;
                };
                let ctx = site.ctx();
                let recorded = ctx.media.files().references(first).await.expect("read");
                if recorded.is_empty() || done.swap(true, SeqCst) {
                    return;
                }
                ctx.media.uses().fail_recording_of(None);
                remove_plugins_records(ctx).await;
                plugin_record_at(ctx, "new", json!({ "n": 1 })).await;
                plugin_record_at(ctx, "0001", json!({ "n": 2 })).await;
                corlith_kernel::file_uses::collect(ctx)
                    .await
                    .expect("a whole run");
            })
        }));
    }
    let ended = corlith_kernel::file_uses::collect(ctx).await;
    assert!(done.load(SeqCst), "the batch was recorded one by one");
    assert_eq!(
        ctx.media.files().references(second.id).await.expect("read"),
        [],
        "a record that does not name the file holds it"
    );
    let shown = site.upload().await;
    plugin_record_at(
        behind.context(),
        "one",
        json!({ "about": split_by_a_tag(&shown) }),
    )
    .await;
    site.collect().await;
    site.assert_kept(&shown, "a record of the plugin installed again")
        .await;
    ended.expect_err("a run that lost its place ends");
}

/// The plugins' row, changed by hand.
async fn set_plugins_row(
    ctx: &AppContext,
    column: &'static str,
    value: corlith_db::sea_query::Expr,
) {
    let changed = ctx
        .db
        .execute(
            &corlith_db::sea_query::Query::update()
                .table("plugin_record_stores")
                .value(column, value)
                .to_owned(),
        )
        .await
        .expect("changed");
    assert_eq!(changed, 1);
}

/// BH1: neither a number above the count of writes nor one stored by the code before, which did not
/// look whether it still counted the same records, says that a record was read.
#[corlith_db::test]
async fn bh1_a_number_that_cannot_be_relied_on_is_not(db: Db) {
    use corlith_db::sea_query::Expr;
    let site = Site::new(db.clone()).await;
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    let behind = [outdated_instance(&db).await, outdated_instance(&db).await];
    store_format(&site, rich(true)).await;
    plugin_record_at(ctx, "zero", json!({ "n": 0 })).await;
    site.collect().await;
    for (app, by_the_code_before) in behind.iter().zip([false, true]) {
        let shown = site.upload().await;
        plugin_record_at(
            app.context(),
            "one",
            json!({ "about": split_by_a_tag(&shown) }),
        )
        .await;
        if by_the_code_before {
            let with = format!(
                "{}:{}",
                corlith_kernel::file_uses::USES_VERSION,
                items_read(&site).await["formats"]
                    .as_str()
                    .expect("a digest")
            );
            set_plugins_row(ctx, "names_read_with", Expr::val(with)).await;
            set_plugins_row(ctx, "names_read", Expr::col("writes")).await;
        } else {
            set_plugins_row(ctx, "names_read", Expr::val(1_000_i64)).await;
        }
        site.collect().await;
        site.assert_kept(&shown, "a record behind such a number")
            .await;
    }
}

/// BH1: no number above the count of writes is stored, should that ever be set back.
#[corlith_db::test]
async fn bh1_no_number_above_the_count_of_writes_is_stored(db: Db) {
    use corlith_db::sea_query::{Expr, Query};
    let site = Arc::new(Site::new(db).await);
    let ctx = site.ctx();
    let weak = Arc::downgrade(&site);
    store_format(&site, rich(false)).await;
    between_two_readings_of_records(&site, move || {
        let site = weak.upgrade().expect("the site");
        async move {
            set_plugins_row(site.ctx(), "names_read", Expr::val(1_i64)).await;
            set_plugins_row(site.ctx(), "writes", Expr::val(1_i64)).await;
        }
    })
    .await;
    corlith_kernel::file_uses::collect(ctx)
        .await
        .expect_err("a run that lost its place ends");
    let (writes, read): (i64, i64) = ctx
        .db
        .fetch_one(
            &Query::select()
                .columns(["writes", "names_read"])
                .from("plugin_record_stores")
                .to_owned(),
        )
        .await
        .expect("read");
    assert_eq!((writes, read), (1, 1));
}

/// Sixty-seventh review BH4: a record whose file only a reading of the records found lets go of it
/// when it is deleted.
#[corlith_db::test]
async fn bh4_a_record_read_again_lets_go_of_its_file(db: Db) {
    let site = Site::new(db.clone()).await;
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    let behind = outdated_instance(&db).await;
    store_format(&site, rich(true)).await;
    let shown = site.upload().await;
    plugin_record_at(
        behind.context(),
        "one",
        json!({ "about": split_by_a_tag(&shown) }),
    )
    .await;
    let references = || async {
        let found = ctx.media.files().references(shown.id).await;
        found.expect("read").len()
    };
    assert_eq!(references().await, 0, "known before it is read again");
    site.collect().await;
    assert_eq!(references().await, 1);
    corlith_kernel::plugin_records::service_of(ctx)
        .delete(&name("shop"), "things", "one", None)
        .await
        .expect("deleted");
    assert_eq!(references().await, 0);
    site.collect().await;
    site.assert_collected(&shown, "a file only a deleted record named")
        .await;
}

/// Records that no run gets to the end of hold collection: after a day a warning says so.
#[corlith_db::test]
async fn plugins_records_never_read_in_full_are_warned_of(db: Db) {
    let site = Arc::new(Site::new(db).await);
    let ctx = site.ctx();
    site.collect().await;
    let mut read = items_read(&site).await;
    read["since"] = json!(read["since"].as_u64().expect("a time") - 2 * DAY);
    ctx.kv
        .namespace(name("media"))
        .set("file_uses_items", &read)
        .await
        .expect("last read two days ago");
    let held = Arc::new(tokio::sync::Notify::new());
    {
        let held = Arc::clone(&held);
        between_two_readings_of_records(&site, move || {
            let held = Arc::clone(&held);
            async move {
                held.notify_one();
                std::future::pending::<()>().await;
            }
        })
        .await;
    }
    let behind = || async {
        let behind = corlith_kernel::file_uses::late_saves_behind(ctx).await;
        behind.expect("read").is_some()
    };
    assert!(!behind().await);
    let run = {
        let ctx = ctx.clone();
        tokio::spawn(async move { corlith_kernel::file_uses::collect(&ctx).await })
    };
    reached(&held).await;
    run.abort();
    let _ = run.await;
    assert!(behind().await, "a run stopped in the records");
    site.collect().await;
    assert!(!behind().await, "a run that read them");
}

/// A record whose value is not JSON holds collection like any place that fails, and is listed; it
/// does not end the run.
#[corlith_db::test]
async fn a_plugins_record_that_is_not_json_is_listed(db: Db) {
    use corlith_db::sea_query::{Expr, Query};
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let garbage = site.upload().await;
    let store = |id: &'static str, value: &'static str| async move {
        ctx.db
            .execute(
                &Query::update()
                    .table("plugin_records")
                    .value("value", value)
                    .and_where(Expr::col("id").eq(id))
                    .to_owned(),
            )
            .await
            .expect("stored");
    };
    plugin_record_at(ctx, "one", json!({})).await;
    store("one", "{").await;
    site.collect().await;
    site.assert_kept(&garbage, "a run that cannot read a record")
        .await;
    let failed = corlith_kernel::file_uses::unreadable(ctx).await;
    assert_eq!(
        failed.expect("read").listed,
        ["plugin_record:shop:things:one"]
    );
    store("one", "{}").await;
    site.collect().await;
    site.assert_collected(&garbage, "a file nothing names")
        .await;
}

/// What a run read of a plugin's records is not read again by the next: the plugin's count of its writes says what is new.
#[corlith_db::test]
async fn plugins_records_are_read_once(db: Db) {
    use corlith_db::sea_query::{Expr, Query};
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let file = site.upload().await;
    let holder = corlith_media::holder_type("plugin_record:");
    // In use beside, so it is there whatever is known of the record.
    let address = format!("<p>/files/{}</p>", file.id);
    site.note(json!({ "body": text("rich", &address) })).await;
    plugin_record_at(ctx, "one", json!({ "picture": file.id })).await;
    site.collect().await;
    let forget = || async {
        ctx.db
            .execute(
                &Query::delete()
                    .from_table("file_references")
                    .and_where(Expr::col("entity_type").eq(holder.as_str()))
                    .to_owned(),
            )
            .await
            .expect("forgotten");
    };
    let named = || async {
        let found = ctx.media.files().references(file.id).await;
        found
            .expect("read")
            .iter()
            .any(|reference| reference.entity_type == holder)
    };
    forget().await;
    plugin_record_at(ctx, "two", json!({ "n": 2 })).await;
    site.collect().await;
    assert!(!named().await, "a record that was read is read again");
    // On demand everything is.
    read_with_these_formats(&site).await;
    assert!(named().await, "a recording on demand left a record out");
}

/// A site recorded by older code records what plugins keep once more, too: a file a record names,
/// and one a plugin saved.
#[corlith_db::test]
async fn what_plugins_keep_is_part_of_the_record_of_a_site(db: Db) {
    use corlith_db::sea_query::{Expr, Query};
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let (named, saved, garbage) = (
        site.upload().await,
        site.upload().await,
        site.upload().await,
    );
    plugin_record(&site, json!({ "picture": named.id })).await;
    ctx.db
        .execute(
            &Query::insert()
                .into_table("plugin_media")
                .columns(["plugin", "file_id", "saved", "alt", "bytes"])
                .values([
                    "shop".into(),
                    saved.id.into(),
                    true.into(),
                    "".into(),
                    1_i64.into(),
                ])
                .expect("a row")
                .to_owned(),
        )
        .await
        .expect("saved");
    ctx.db
        .execute(
            &Query::delete()
                .from_table("file_references")
                .and_where(Expr::col("file_id").eq(named.id))
                .to_owned(),
        )
        .await
        .expect("forgotten");
    ctx.kv
        .namespace(name("media"))
        .set("file_uses_recorded", &json!(4))
        .await
        .expect("marked by version 4, which knew nothing of plugins");
    site.collect().await;
    site.assert_kept(&named, "a file a plugin's record names")
        .await;
    site.assert_kept(&saved, "a file a plugin saved").await;
    site.assert_collected(&garbage, "a file nothing names")
        .await;
}

/// Fifty-seventh review AX1: only what can name something else is read again. A change of a
/// format's label reads no old item, and a change of its rules none without formatted text.
#[corlith_db::test]
async fn ax1_a_format_change_reads_no_more_than_it_must(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let (cover, garbage) = (site.upload().await, site.upload().await);
    let written = note_from(&site, DAY, json!({ "body": text("rich", "<p>Text.</p>") })).await;
    let plain = note_from(
        &site,
        DAY,
        json!({ "cover": { "file_id": cover.id, "alt": "Grey" } }),
    )
    .await;
    let mut relabelled = rich(true);
    relabelled.label = "Another label".to_owned();
    store_format(&site, relabelled).await;
    // A place that is read again fails, and nothing is collected.
    let fail = |item: &corlith_entity::Entity| {
        ctx.media
            .uses()
            .fail_recording_of(Some(format!("item {}", item.id)));
    };
    fail(&written);
    site.collect().await;
    site.assert_collected(&garbage, "after a change of the label")
        .await;
    let garbage = site.upload().await;
    store_format(&site, rich(false)).await;
    fail(&plain);
    site.collect().await;
    site.assert_collected(&garbage, "an item without formatted text")
        .await;
    site.assert_kept(&cover, "a cover").await;
}

/// Fifty-seventh review AX1: a save by an instance that has not heard of the change yet reads its
/// text with the formats as they were. The next collection reads it again, also when the save got
/// its revision's id before the items were read.
#[corlith_db::test]
async fn ax1_a_save_with_outdated_formats_is_read_again(db: Db) {
    let site = Site::new(db.clone()).await;
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    // One for each save: its own writes make an instance look.
    let mut behind = Vec::new();
    for _ in 0..2 {
        let app = AppBuilder::testing(db.clone())
            .clock(ManualClock::fixed())
            .settings(|settings| settings.cache.sync_interval_ms = 600_000)
            .build()
            .await
            .expect("builds");
        app.context().text.formats().await.expect("read");
        behind.push(app);
    }
    store_format(&site, rich(true)).await;
    site.collect().await;
    let (late, now) = (site.upload().await, site.upload().await);
    for (app, (file, ago)) in behind.iter().zip([(&late, HOUR / 2), (&now, 0)]) {
        let id = uuid::Uuid::now_v7().as_u128() - (u128::from(ago) << 80);
        let saved = corlith_entity::with_next_revision_id(
            uuid::Uuid::from_u128(id),
            app.context().entity_access.create(
                &site.writer,
                name("content"),
                name("note"),
                edit(json!({ "body": split_by_a_tag(file) })),
            ),
        )
        .await
        .expect("saved");
        recorded_at(
            &site,
            saved.revision_id,
            -i64::try_from(ago).expect("a time"),
        )
        .await;
        assert!(
            ctx.media
                .files()
                .references(file.id)
                .await
                .expect("read")
                .is_empty(),
            "the instance knows the change by now: this test shows nothing"
        );
    }
    let garbage = site.upload().await;
    site.collect().await;
    site.assert_kept(&late, "a save under way as the items were read")
        .await;
    site.assert_kept(&now, "a save with outdated formats").await;
    site.assert_collected(&garbage, "a file nothing names")
        .await;
}

/// Fifty-seventh review AX1: a format that changes while the items are read holds that run's
/// collection, with a warning until a later run has read them.
#[corlith_db::test]
async fn ax1_a_format_changed_while_the_items_are_read_holds_collection(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let garbage = site.upload().await;
    note_from(&site, DAY, json!({ "body": text("rich", "<p>Text.</p>") })).await;
    store_format(&site, rich(false)).await;
    // The format the next batch finds stored, and whether the warning stands by then.
    let change = Arc::new(std::sync::Mutex::new(Some((rich(true), true))));
    {
        let (changing, change) = (ctx.clone(), Arc::clone(&change));
        ctx.media.uses().pause_passes_at(Arc::new(move |point| {
            let ctx = changing.clone();
            let change = if point == corlith_kernel::file_uses::PassPoint::Items {
                change.lock().expect("not poisoned").take()
            } else {
                None
            };
            Box::pin(async move {
                if let Some((format, warned)) = change {
                    assert_eq!(formats_warning(&ctx).await, warned);
                    corlith_kernel::text::save_format(&ctx, &Actor::testing_operator(), format)
                        .await
                        .expect("changed");
                }
            })
        }));
    }
    site.collect().await;
    site.assert_kept(&garbage, "a format changed meanwhile")
        .await;
    assert!(formats_warning(ctx).await);
    assert!(
        !corlith_kernel::file_uses::formats_recorded(ctx)
            .await
            .expect("read")
    );
    site.collect().await;
    site.assert_collected(&garbage, "the next run").await;
    assert!(!formats_warning(ctx).await);
    // The same in a run that began with nothing to read again but the last saves.
    let garbage = site.upload().await;
    *change.lock().expect("not poisoned") = Some((rich(false), false));
    site.collect().await;
    assert!(change.lock().expect("not poisoned").is_none(), "changed");
    site.assert_kept(&garbage, "a format changed during the last saves")
        .await;
    assert!(formats_warning(ctx).await);
    site.collect().await;
    site.assert_collected(&garbage, "the run after that").await;
    assert!(!formats_warning(ctx).await);
}

/// Fifty-seventh review AX1: a reading of the items that is stopped (the job's time limit on a
/// large site, a restart) goes on where it was, so it ends however long it takes. It never goes on
/// past an item that failed.
#[corlith_db::test]
async fn ax1_a_stopped_reading_of_the_items_goes_on_where_it_was(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    let (shown, garbage) = (site.upload().await, site.upload().await);
    let body = json!({ "body": text("rich", "<p>Text.</p>") });
    let first = note_from(&site, DAY, body.clone()).await;
    for _ in 0..24 {
        note_from(&site, DAY, body.clone()).await;
    }
    note_from(&site, DAY, json!({ "body": split_by_a_tag(&shown) })).await;
    read_with_these_formats(&site).await;
    store_format(&site, rich(true)).await;
    let fail_first = || {
        ctx.media
            .uses()
            .fail_recording_of(Some(format!("item {}", first.id)));
    };
    // The first item fails: the reading starts over with it.
    fail_first();
    site.collect().await;
    site.assert_kept(&garbage, "an item that could not be read")
        .await;
    site.collect().await;
    site.assert_kept(&garbage, "an item that still cannot be read")
        .await;
    ctx.media.uses().fail_recording_of(None);
    // Stopped before the second batch.
    let held = Arc::new(tokio::sync::Notify::new());
    let batches = Arc::new(std::sync::atomic::AtomicU32::new(0));
    {
        let held = Arc::clone(&held);
        ctx.media.uses().pause_passes_at(Arc::new(move |point| {
            let held = Arc::clone(&held);
            let hold = point == corlith_kernel::file_uses::PassPoint::Items
                && batches.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1;
            Box::pin(async move {
                if hold {
                    held.notify_one();
                    std::future::pending::<()>().await;
                }
            })
        }));
    }
    let stopped = {
        let ctx = ctx.clone();
        tokio::spawn(async move { corlith_kernel::file_uses::collect(&ctx).await })
    };
    reached(&held).await;
    stopped.abort();
    let _ = stopped.await;
    site.collect_recorded_only().await;
    site.assert_kept(&garbage, "the items are read in part")
        .await;
    // The first item would fail if it were read again.
    fail_first();
    site.collect().await;
    site.assert_kept(&shown, "an item the first run did not reach")
        .await;
    site.assert_collected(&garbage, "the reading went on").await;
}

/// How far the items were read, as stored.
async fn items_read(site: &Site) -> Value {
    site.ctx()
        .kv
        .namespace(name("media"))
        .get("file_uses_items")
        .await
        .expect("read")
        .expect("stored")
}

/// Fifty-seventh review AX1: the reading of what was saved since does not go on past a save that
/// fails, nor past the present when an instance whose clock is ahead gave a revision its id.
#[corlith_db::test]
async fn ax1_no_save_is_passed_over(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let now = || u64::try_from(uuid::Uuid::now_v7().as_u128() >> 80).expect("a time");
    let mut read = items_read(&site).await;
    read["since"] = json!(now() - 2 * DAY);
    ctx.kv
        .namespace(name("media"))
        .set("file_uses_items", &read)
        .await
        .expect("last read two days ago");
    // Saved without a record of what its text names.
    let file = site.upload().await;
    let note = note_from(&site, 5 * HOUR, json!({ "body": split_by_a_tag(&file) })).await;
    ctx.db
        .execute(
            &corlith_db::sea_query::Query::delete()
                .from_table("file_references")
                .to_owned(),
        )
        .await
        .expect("forgotten");
    ctx.db
        .execute(
            &corlith_db::sea_query::Query::update()
                .table("files")
                .value("status", "temporary")
                .to_owned(),
        )
        .await
        .expect("temporary");
    site.note(json!({ "body": text("rich", "<p>A later save.</p>") }))
        .await;
    ctx.media
        .uses()
        .fail_recording_of(Some(format!("item {}", note.id)));
    site.collect().await;
    // Before anything else is saved: a later reading that starts over would hide that this one went
    // on past the save that failed (sixty-second review BC3).
    let failed_at = items_read(&site).await;
    assert_eq!(failed_at["since"], read["since"], "a save failed");
    assert_eq!(failed_at["late"], Value::Null, "nor is one behind it kept");
    ctx.media.uses().fail_recording_of(None);
    // A revision of tomorrow, and a run stopped behind it.
    let id = uuid::Uuid::now_v7().as_u128() + (u128::from(DAY) << 80);
    let tomorrow = corlith_entity::with_next_revision_id(
        uuid::Uuid::from_u128(id),
        site.note(json!({ "body": text("rich", "<p>Tomorrow.</p>") })),
    )
    .await;
    recorded_at(
        &site,
        tomorrow.revision_id,
        i64::try_from(DAY).expect("a time"),
    )
    .await;
    let held = Arc::new(tokio::sync::Notify::new());
    let batches = Arc::new(std::sync::atomic::AtomicU32::new(0));
    {
        let held = Arc::clone(&held);
        ctx.media.uses().pause_passes_at(Arc::new(move |point| {
            let held = Arc::clone(&held);
            let hold = point == corlith_kernel::file_uses::PassPoint::Items
                && batches.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 2;
            Box::pin(async move {
                if hold {
                    held.notify_one();
                    std::future::pending::<()>().await;
                }
            })
        }));
    }
    let stopped = {
        let ctx = ctx.clone();
        tokio::spawn(async move { corlith_kernel::file_uses::collect(&ctx).await })
    };
    reached(&held).await;
    stopped.abort();
    let _ = stopped.await;
    let stopped_at = items_read(&site).await;
    assert_eq!(stopped_at["since"], read["since"], "not read to the end");
    let place = stopped_at["late"]["after"]["at"].as_u64().expect("a time") / 1_000;
    assert!(place > now() - HOUR, "the run got as far as the last save");
    // Saved with the place of the reading beyond it.
    assert!(place > now() + HOUR, "the run got as far as tomorrow");
    let after = site.upload().await;
    site.note(json!({ "body": split_by_a_tag(&after) })).await;
    forget_uses(&site).await;
    site.collect().await;
    let since = items_read(&site).await["since"].as_u64().expect("a time");
    assert!(since <= now(), "saves until tomorrow would be passed over");
    site.assert_kept(&file, "a save that failed to be read at first")
        .await;
    site.assert_kept(&after, "a save before one of tomorrow")
        .await;
}

/// Fifty-seventh review AX1: what newer code found in the items is not marked as found by this
/// code's reading, which may miss some of it, neither on demand nor before a collection.
#[corlith_db::test]
async fn ax1_older_code_leaves_the_reading_of_the_items_to_newer_code(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let before = items_read(&site).await;
    ctx.kv
        .namespace(name("media"))
        .set(
            "file_uses_recorded",
            &json!(corlith_kernel::file_uses::USES_VERSION + 1),
        )
        .await
        .expect("marked by newer code");
    store_format(&site, rich(false)).await;
    corlith_kernel::file_uses::record_existing(ctx)
        .await
        .expect("recorded");
    assert_eq!(items_read(&site).await, before, "on demand");
    site.collect().await;
    assert_eq!(items_read(&site).await, before, "before a collection");
}

/// Fifty-seventh review AX1, AX6: the record names the formats it was made with, so a site recorded
/// by the version before it reads everything again, plain values too.
#[corlith_db::test]
async fn ax6_a_site_recorded_at_version_3_is_recorded_again(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let file = site.upload().await;
    let id = file.id.to_string();
    let note = note_from(&site, DAY, json!({})).await;
    site.store_unrecorded(
        note.id,
        json!({ "link": format!("/files/{}\n  {}", &id[..9], &id[9..]) }),
    )
    .await;
    ctx.kv
        .namespace(name("media"))
        .set("file_uses_recorded", &json!(3))
        .await
        .expect("marked by version 3");
    site.collect().await;
    site.assert_kept(&file, "a value version 3 did not read in full")
        .await;
}

/// Y6 (exploit): a holder's rows were replaced by id alone, and a key/value entry's id was the
/// UUID in its name whenever the part after `kv:` parsed as one — `urn:uuid:<id>` does. An
/// entry in namespace `urn` under key `uuid:<item id>` then took the item's id, and its write
/// deleted the item's rows: the field that shows the file, and with it the file's use.
/// Holders are told apart by kind and id now, and only row kinds use their row's id.
#[corlith_db::test]
async fn y6_a_holder_never_replaces_another_kinds_rows(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let file = site.upload().await;
    let note = site
        .note(json!({ "cover": { "file_id": file.id, "alt": "Grey" } }))
        .await;
    ctx.kv
        .namespace(name("urn"))
        .set(&format!("uuid:{}", note.id), &json!({ "nothing": true }))
        .await
        .expect("an entry whose name holds the item's id");
    let references = ctx.media.files().references(file.id).await.expect("read");
    assert!(
        references
            .iter()
            .any(|reference| reference.entity_id == note.id && reference.shows()),
        "the item's field row is gone: {references:?}"
    );
    site.collect_recorded_only().await;
    site.assert_kept(&file, "the item's cover").await;
}

/// Thirty-second review (tests that do not prove their claim): naming a private file grants
/// nothing. An account writes someone else's private file's address into its own published
/// text; neither it nor a visitor of that text is served the file, through its address, the
/// web API, a signed rendition the page gives, or a preview's file list — and the name does not
/// let it attach the file to a field.
#[corlith_db::test]
async fn naming_a_private_file_grants_no_access_to_it(db: Db) {
    use axum::body::Body;
    use axum::http::Request;
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let mallory = site
        .account("mallory", &[NOTE_WRITER, &["api.tokens.own"]].concat())
        .await;
    let secret = site.upload_as(&site.writer, Visibility::Private).await;
    let note = site
        .note_as(
            &mallory,
            json!({ "body": text("rich", &format!(
                "<p><img src=\"/files/{0}\" alt=\"\"> <a href=\"/files/renditions/thumb/{0}\">t</a></p>",
                secret.id
            )) }),
        )
        .await;
    let anonymous = ctx.access.principal_for(None).await.expect("anonymous");
    for (who, principal) in [("its writer", &mallory), ("a visitor", &anonymous)] {
        assert!(
            !ctx.media
                .may_view(ctx, principal, &secret)
                .await
                .expect("checked"),
            "{who} may view the file"
        );
        assert!(
            matches!(
                ctx.media
                    .serve(
                        ctx,
                        principal,
                        secret.id,
                        &Method::GET,
                        &HeaderMap::new(),
                        None
                    )
                    .await,
                Err(corlith_core::Error::NotFound(_))
            ),
            "{who} is served the file"
        );
    }
    // The item's page lists no file: no signed rendition is made for it.
    let subtype = ctx
        .subtypes
        .get(&name("content"), &name("note"))
        .await
        .expect("subtype");
    let media = ctx
        .media
        .page_media(&subtype, &note.fields)
        .await
        .expect("page media");
    assert!(media.files.is_empty(), "{:?}", media.files);
    // A preview's file list leaves it out.
    let mut listed = Map::new();
    listed.insert(
        secret.id.to_string(),
        serde_json::to_value(ctx.media.view(&secret)).expect("view"),
    );
    let previewable = ctx
        .media
        .previewable(ctx, &mallory, &subtype, Some(&note), listed)
        .await
        .expect("checked");
    assert!(previewable.is_empty(), "{previewable:?}");
    // The web API answers as for a file that does not exist.
    let token = corlith_kernel::governance::api_tokens::create(
        ctx,
        &Actor::testing_operator(),
        corlith_kernel::governance::api_tokens::NewToken {
            owner: mallory.user_id().expect("an account"),
            name: "test".to_owned(),
            scopes: None,
            expires_in_days: None,
        },
    )
    .await
    .expect("token")
    .token
    .expose()
    .to_owned();
    let response = corlith_http::testing::TestClient::new(site.app.router())
        .send_without_xsrf(
            Request::builder()
                .uri(format!("/api/v1/files/{}", secret.id))
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .expect("request"),
        )
        .await;
    assert_eq!(
        response.status,
        StatusCode::NOT_FOUND,
        "{}",
        response.text()
    );
    // Naming it is no hold on it: attaching it to a field is refused as someone else's file.
    let refused = ctx
        .entity_access
        .update(
            &mallory,
            note.id,
            note.revision_id,
            edit(json!({
                "body": note.fields["body"].clone(),
                "cover": { "file_id": secret.id, "alt": "Mine now" },
            })),
        )
        .await;
    assert!(
        matches!(&refused, Err(corlith_core::Error::Validation(errors)) if !errors.get("fields.cover").is_empty()),
        "{refused:?}"
    );
}

/// Thirty-second review (tests that do not prove their claim): the backfill records every
/// place, not only an item's text and a document. Everything is written through the site's
/// normal paths, then every record of what is named is removed and every file made temporary
/// — a site stored before uses were recorded. Before anything is collected, the backfill
/// records each place again: an item's text and Markdown, an older revision, a document, a
/// key/value entry, a working copy and a redirect. A backfill stopped part way leaves the site
/// unmarked, so nothing is collected until one completes.
#[corlith_db::test]
async fn the_backfill_records_every_place_and_marks_only_when_complete(db: Db) {
    use corlith_kernel::file_uses::PassPoint;
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let in_text = site.upload().await;
    let in_markdown = site.upload().await;
    let in_revision = site.upload().await;
    let in_document = site.upload().await;
    let in_entry = site.upload().await;
    let in_copy = site.upload().await;
    let in_redirect = site.upload().await;
    site.note(json!({ "body": link_to(&in_text) })).await;
    site.note(json!({ "body": text("markdown", &format!("![x](/files/{})", in_markdown.id)) }))
        .await;
    let revised = site
        .note(json!({ "cover": { "file_id": in_revision.id, "alt": "Grey" } }))
        .await;
    ctx.entity_access
        .update(
            &site.writer,
            revised.id,
            revised.revision_id,
            edit(json!({ "cover": null })),
        )
        .await
        .expect("only the older revision names it");
    ctx.config
        .set("example.banner", &json!({ "image": in_document.id }))
        .await
        .expect("document");
    ctx.kv
        .namespace(name("plugin_banner"))
        .set(
            "settings",
            &json!({ "image": format!("/files/{}", in_entry.id) }),
        )
        .await
        .expect("entry");
    let mut fields = Map::new();
    fields.insert(
        "cover".to_owned(),
        json!({ "file_id": in_copy.id, "alt": "Grey" }),
    );
    working::save(
        ctx,
        &site.writer,
        &Subject::Item {
            entity_type: name("content"),
            id: revised.id,
        },
        "default",
        None,
        None,
        Draft {
            title: "Note".to_owned(),
            published: true,
            fields,
        },
    )
    .await
    .expect("autosaved");
    corlith_kernel::paths::save_redirect(
        ctx,
        &Actor::testing_operator(),
        None,
        "/leaflet",
        &format!("/files/{}", in_redirect.id),
        302,
    )
    .await
    .expect("redirect");
    // As a site stored before any use was recorded.
    ctx.db
        .execute(
            &corlith_db::sea_query::Query::delete()
                .from_table("file_references")
                .to_owned(),
        )
        .await
        .expect("forgotten");
    ctx.db
        .execute(
            &corlith_db::sea_query::Query::update()
                .table("files")
                .value("status", "temporary")
                .to_owned(),
        )
        .await
        .expect("temporary");
    ctx.kv
        .namespace(name("media"))
        .delete("file_uses_recorded")
        .await
        .expect("unmarked");
    // A backfill stopped part way (held after the items, then abandoned) leaves no mark.
    let held = Arc::new(tokio::sync::Notify::new());
    let first = Arc::new(std::sync::atomic::AtomicBool::new(true));
    {
        let (held, first) = (Arc::clone(&held), Arc::clone(&first));
        ctx.media.uses().pause_passes_at(Arc::new(move |point| {
            let held = Arc::clone(&held);
            let hold = point == PassPoint::Configuration
                && first.swap(false, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async move {
                if hold {
                    held.notify_one();
                    std::future::pending::<()>().await;
                }
            })
        }));
    }
    let stopped = {
        let ctx = ctx.clone();
        tokio::spawn(async move { corlith_kernel::file_uses::record_existing(&ctx).await })
    };
    reached(&held).await;
    stopped.abort();
    let _ = stopped.await;
    assert!(
        !corlith_kernel::file_uses::recorded(ctx)
            .await
            .expect("read"),
        "a backfill stopped part way marked the site recorded"
    );
    site.clock.advance(PAST_GRACE);
    assert_eq!(
        ctx.media.collect_garbage().await.expect("ran"),
        0,
        "an unmarked site collects nothing"
    );
    // A complete backfill (here the collection job's own, unheld) records every place.
    corlith_kernel::file_uses::record_existing(ctx)
        .await
        .expect("recorded");
    assert!(
        corlith_kernel::file_uses::recorded(ctx)
            .await
            .expect("read")
    );
    site.collect_recorded_only().await;
    for (file, place) in [
        (&in_text, "an item's text"),
        (&in_markdown, "Markdown"),
        (&in_revision, "an older revision"),
        (&in_document, "a configuration document"),
        (&in_entry, "a key/value entry"),
        (&in_copy, "a working copy"),
        (&in_redirect, "a redirect"),
    ] {
        site.assert_kept(file, place).await;
    }
}

/// Y4: once newer code has recorded which stored files are named, an instance on this (older)
/// code collects nothing — a file nothing it knows of names stays — and its backfill does not
/// lower the mark.
#[corlith_db::test]
async fn y4_older_code_collects_nothing_on_a_site_newer_code_recorded(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let file = site.upload().await;
    let newer = corlith_kernel::file_uses::USES_VERSION + 1;
    ctx.kv
        .namespace(name("media"))
        .set("file_uses_recorded", &json!(newer))
        .await
        .expect("marked by newer code");
    site.collect().await;
    site.assert_kept(&file, "a file this code knows nothing names")
        .await;
    corlith_kernel::file_uses::record_existing(ctx)
        .await
        .expect("recorded");
    assert_eq!(
        corlith_kernel::file_uses::recorded_version(ctx)
            .await
            .expect("read"),
        newer
    );
    // Back on this code's record, the same file is collected.
    ctx.kv
        .namespace(name("media"))
        .set(
            "file_uses_recorded",
            &json!(corlith_kernel::file_uses::USES_VERSION),
        )
        .await
        .expect("marked");
    site.collect().await;
    site.assert_collected(&file, "a file nothing names").await;
}

/// The tripwire: every text, JSON and UUID column of every table is classified in
/// `file_uses::PLACES`, and nothing classified is missing from the database.
#[corlith_db::test]
async fn every_stored_column_says_whether_it_can_name_a_file(db: Db) {
    let site = Site::new(db).await;
    let migrations = &site.app.report().migrations;
    assert!(
        !migrations.is_empty(),
        "a fresh database applies every migration"
    );
    let (columns, unreadable) = corlith_kernel::file_uses::stored_columns(migrations);
    let acknowledged: Vec<&str> = corlith_kernel::file_uses::RAW_STEPS
        .iter()
        .map(|(step, _)| *step)
        .collect();
    for step in &acknowledged {
        assert!(
            unreadable.iter().any(|found| found == step),
            "file_uses::RAW_STEPS lists {step}, which creates or changes no column"
        );
    }
    let unread: Vec<&String> = unreadable
        .iter()
        .filter(|step| !acknowledged.contains(&step.as_str()))
        .collect();
    assert!(
        unread.is_empty(),
        "raw migration steps that create a table or add or change a column cannot be read here; \
         use the schema's steps, or list the step in file_uses::RAW_STEPS with what it holds: \
         {unread:?}"
    );
    let classified: BTreeSet<(String, String)> = corlith_kernel::file_uses::PLACES
        .iter()
        .map(|(table, column, _)| ((*table).to_owned(), (*column).to_owned()))
        .collect();
    let missing: Vec<String> = columns
        .iter()
        .filter(|column| !classified.contains(*column))
        .map(|(table, column)| format!("(\"{table}\", \"{column}\")"))
        .collect();
    assert!(
        missing.is_empty(),
        "columns that do not say whether they can name a file (add each to file_uses::PLACES, \
         and record what it names if it can):\n{}",
        missing.join("\n")
    );
    let stale: Vec<&(String, String)> = classified
        .iter()
        .filter(|column| !columns.contains(*column))
        .collect();
    assert!(stale.is_empty(), "classified but not stored: {stale:?}");
}

/// Y8: the tripwire reads raw steps by their words, not by one spelling: a column added without
/// `COLUMN`, a table created across a line break or as a virtual table, and a column's type
/// changed are all seen; an index or a constraint added is not a column.
#[test]
fn y8_raw_steps_that_change_columns_are_seen_in_any_spelling() {
    use corlith_kernel::file_uses::changes_columns;
    for sql in [
        "ALTER TABLE t ADD c TEXT",
        "alter table t add column c text",
        "ALTER TABLE t\n  ADD\tlogo_id UUID",
        "CREATE\nTABLE t (id UUID)",
        "CREATE TEMPORARY TABLE t (id UUID)",
        "CREATE VIRTUAL TABLE t USING fts5(a)",
        "CREATE TABLE IF NOT EXISTS t (id UUID)",
        "ALTER TABLE t ALTER COLUMN c TYPE UUID USING c::uuid",
        "ALTER TABLE t MODIFY c VARCHAR(255)",
        "ALTER TABLE t CHANGE c d TEXT",
        "ALTER TABLE t RENAME COLUMN c TO d",
        "ALTER TABLE t ADD",
    ] {
        assert!(changes_columns(sql), "{sql}");
    }
    for sql in [
        "CREATE INDEX i ON t (c)",
        "ALTER TABLE t ADD FULLTEXT INDEX i (c)",
        "ALTER TABLE t ADD CONSTRAINT k UNIQUE (c)",
        "ALTER TABLE t ADD PRIMARY KEY (c)",
        "INSERT INTO t (id) VALUES ('table')",
        "CREATE TRIGGER g BEFORE UPDATE ON t BEGIN SELECT 1; END",
    ] {
        assert!(!changes_columns(sql), "{sql}");
    }
}

/// Thirty-ninth review AF8: an original that a look after a stopped deletion found missing is
/// reported where an operator looks — the removal job's warning, shown on the health endpoint
/// (and on the status page, which lists the same warnings) — until its file goes, and the
/// warning clears then.
#[corlith_db::test]
async fn af8_a_lost_original_is_reported_on_the_health_endpoint(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let file = site.upload().await;
    let files = ctx.media.files();
    files
        .look_again_at(&file.backend, file.storage_key.as_str(), file.id)
        .await
        .expect("a look recorded");
    let storages = ctx.media.media().service.storages();
    storages
        .get(&file.backend)
        .expect("its store")
        .delete(&file.storage_key)
        .await
        .expect("the bytes are gone");
    ctx.media
        .remove_objects(ctx)
        .await
        .expect("the removal job");
    let (lost, total) = files.lost_originals(10).await.expect("listed");
    assert_eq!((lost.len(), total), (1, 1));
    let health = |router: axum::Router| async move {
        corlith_http::testing::TestClient::new(router)
            .get(corlith_kernel::HEALTH_PATH)
            .await
            .text()
    };
    let text = health(site.app.router()).await;
    assert!(
        text.contains("missing their stored bytes"),
        "the health endpoint says so: {text}"
    );
    // The file goes: so does the report.
    files.delete(file.id, storages).await.expect("deleted");
    ctx.media
        .remove_objects(ctx)
        .await
        .expect("the removal job");
    assert_eq!(files.lost_originals(10).await.expect("listed").1, 0);
    let text = health(site.app.router()).await;
    assert!(!text.contains("missing their stored bytes"), "{text}");
}

/// Stops runs of the collection job where they are about to read their next batch of items or late
/// saves, as the job's time limit or a restart stops them.
struct Stops {
    held: Arc<tokio::sync::Notify>,
    /// How many batches are let through before the run is held; none for no hold.
    after: Arc<std::sync::Mutex<Option<u32>>>,
}

impl Stops {
    fn of(ctx: &AppContext) -> Self {
        let stops = Self {
            held: Arc::new(tokio::sync::Notify::new()),
            after: Arc::default(),
        };
        let (held, after) = (Arc::clone(&stops.held), Arc::clone(&stops.after));
        ctx.media.uses().pause_passes_at(Arc::new(move |point| {
            let held = Arc::clone(&held);
            let hold = point == corlith_kernel::file_uses::PassPoint::Items && {
                let mut after = after.lock().expect("not poisoned");
                match *after {
                    Some(0) => {
                        *after = None;
                        true
                    }
                    Some(left) => {
                        *after = Some(left - 1);
                        false
                    }
                    None => false,
                }
            };
            Box::pin(async move {
                if hold {
                    held.notify_one();
                    std::future::pending::<()>().await;
                }
            })
        }));
        stops
    }

    /// One run, stopped after `batches` batches if it gets that far. Whether it was stopped.
    async fn collect(&self, ctx: &AppContext, batches: u32) -> bool {
        *self.after.lock().expect("not poisoned") = Some(batches);
        let mut run = {
            let ctx = ctx.clone();
            tokio::spawn(async move { corlith_kernel::file_uses::collect(&ctx).await })
        };
        let ended = tokio::select! {
            () = reached(&self.held) => None,
            ended = &mut run => Some(ended),
        };
        *self.after.lock().expect("not poisoned") = None;
        match ended {
            Some(ended) => {
                ended.expect("joined").expect("the run ended");
                false
            }
            None => {
                run.abort();
                let _ = run.await;
                true
            }
        }
    }
}

/// As if nothing had recorded what is stored: a save read with outdated formats, for each of them.
async fn forget_uses(site: &Site) {
    use corlith_db::sea_query::Query;
    let db = &site.ctx().db;
    db.execute(&Query::delete().from_table("file_references").to_owned())
        .await
        .expect("forgotten");
    db.execute(
        &Query::update()
            .table("files")
            .value("status", "temporary")
            .to_owned(),
    )
    .await
    .expect("temporary");
}

async fn is_stored(site: &Site, file: &FileRecord) -> bool {
    !site
        .ctx()
        .media
        .files()
        .find(&[file.id])
        .await
        .expect("read")
        .is_empty()
}

fn formatted(markup: &str) -> Value {
    json!({ "body": text("rich", markup) })
}

/// Fifty-ninth review AZ1 (exploit): each run began an hour before the last one that got further
/// than an hour. With more saves in an hour than a run could read before the job's time limit
/// stopped it, every run read the same ones, and nothing was collected again.
#[corlith_db::test]
async fn az1_a_burst_of_saves_larger_than_a_run_is_read_in_the_end(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let garbage = site.upload().await;
    for _ in 0..90 {
        site.note(formatted("<p>Text.</p>")).await;
    }
    let stops = Stops::of(ctx);
    let since = items_read(&site).await["since"].clone();
    site.clock.advance(PAST_GRACE);
    assert!(stops.collect(ctx, 3).await, "the first run is stopped");
    assert_eq!(
        items_read(&site).await["since"],
        since,
        "a run that was stopped does not count as a reading"
    );
    for _ in 0..5 {
        stops.collect(ctx, 3).await;
    }
    site.assert_collected(&garbage, "six runs, each of three batches")
        .await;
}

/// Fifty-ninth review AZ1 (exploit): the late saves were read to the last there was, so a site that
/// saves faster than they are read kept a run from ever ending.
#[corlith_db::test]
async fn az1_saves_during_a_reading_do_not_keep_it_from_ending(db: Db) {
    let site = Arc::new(Site::new(db).await);
    let ctx = site.ctx();
    let garbage = site.upload().await;
    let left = Arc::new(std::sync::atomic::AtomicU32::new(40));
    {
        let (site, left) = (Arc::downgrade(&site), Arc::clone(&left));
        ctx.media.uses().pause_passes_at(Arc::new(move |point| {
            use std::sync::atomic::Ordering::SeqCst;
            let site = site.upgrade().filter(|_| {
                point == corlith_kernel::file_uses::PassPoint::Items
                    && left
                        .try_update(SeqCst, SeqCst, |left| left.checked_sub(1))
                        .is_ok()
            });
            Box::pin(async move {
                if let Some(site) = site {
                    site.note(formatted("<p>Text.</p>")).await;
                }
            })
        }));
    }
    site.collect().await;
    site.assert_collected(&garbage, "a run beside steady saves")
        .await;
    assert!(
        left.load(std::sync::atomic::Ordering::SeqCst) > 20,
        "the run read on for as long as there were saves"
    );
}

/// Fifty-ninth review AZ2 (exploit): an item that cannot be read was listed only at the end of a
/// run, and the reading kept nothing of what came before it in the same run's batches after it. A
/// run that was stopped every time said nothing and got nowhere.
#[corlith_db::test]
async fn az2_a_place_that_fails_is_listed_although_the_run_is_stopped(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let garbage = site.upload().await;
    let mut notes = Vec::new();
    for _ in 0..70 {
        notes.push(note_from(&site, DAY, formatted("<p>Text.</p>")).await);
    }
    store_format(&site, rich(false)).await;
    // The 30th, the 31st and the 50th cannot be read.
    let failing = |place: usize| format!("item {}", notes[place].id);
    ctx.media.uses().fail_recording_of(Some(failing(30)));
    let stops = Stops::of(ctx);
    site.clock.advance(PAST_GRACE);
    assert!(stops.collect(ctx, 3).await, "stopped");
    let listed = corlith_kernel::file_uses::unreadable(ctx)
        .await
        .expect("read");
    assert_eq!(listed.listed, vec![failing(30)]);
    // The next goes on with the batch it is in: the first note would fail if it were read again.
    let read = items_read(&site).await;
    ctx.media.uses().fail_recording_of(Some(failing(0)));
    assert!(!stops.collect(ctx, 100).await, "ended");
    assert_ne!(read, items_read(&site).await);
    site.assert_collected(&garbage, "nothing fails any more")
        .await;
    assert_eq!(
        corlith_kernel::file_uses::unreadable(ctx)
            .await
            .expect("read")
            .total,
        0
    );
}

/// Fifty-ninth review AZ3 (exploit): the run that records a site for a new version collected
/// without reading what was saved while it read, by an instance behind on the text formats.
#[corlith_db::test]
async fn az3_a_save_during_a_first_recording_is_read_before_it_collects(db: Db) {
    let site = Arc::new(Site::new(db).await);
    let ctx = site.ctx();
    let (shown, garbage) = (site.upload().await, site.upload().await);
    let cover = site.upload().await;
    ctx.kv
        .namespace(name("media"))
        .set("file_uses_recorded", &json!(3))
        .await
        .expect("marked by version 3");
    let save = Arc::new(std::sync::Mutex::new(Some((
        json!({ "body": split_by_a_tag(&shown) }),
        // A value without formatted text, as older code records less of it.
        json!({ "cover": { "file_id": cover.id, "alt": "Grey" } }),
    ))));
    {
        let (site, save) = (Arc::downgrade(&site), Arc::clone(&save));
        ctx.media.uses().pause_passes_at(Arc::new(move |point| {
            let saves = (point == corlith_kernel::file_uses::PassPoint::Configuration)
                .then(|| save.lock().expect("not poisoned").take())
                .flatten();
            let site = site.upgrade();
            Box::pin(async move {
                if let (Some(site), Some((text, plain))) = (site, saves) {
                    site.note(text).await;
                    site.note(plain).await;
                    forget_uses(&site).await;
                    // The save made a file it names safe for a while.
                    site.clock.advance(PAST_GRACE);
                }
            })
        }));
    }
    site.collect().await;
    assert!(save.lock().expect("not poisoned").is_none(), "saved");
    site.assert_kept(&shown, "a save behind the recording")
        .await;
    site.assert_kept(&cover, "a value saved behind it").await;
    site.assert_collected(&garbage, "the same run collects")
        .await;
}

/// Found beside fifty-seventh review AX1 (exploit): the first recording for a new version started
/// over at each run of the job, so a site too large for one run was never recorded by it.
#[corlith_db::test]
async fn az3_a_first_recording_that_is_stopped_goes_on_where_it_was(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let garbage = site.upload().await;
    let mut notes = Vec::new();
    for _ in 0..90 {
        notes.push(note_from(&site, DAY, formatted("<p>Text.</p>")).await);
    }
    ctx.kv
        .namespace(name("media"))
        .set("file_uses_recorded", &json!(3))
        .await
        .expect("marked by version 3");
    let stops = Stops::of(ctx);
    site.clock.advance(PAST_GRACE);
    assert!(stops.collect(ctx, 3).await, "the first run is stopped");
    assert!(is_stored(&site, &garbage).await, "recorded in part");
    // It would fail if it were read again.
    ctx.media
        .uses()
        .fail_recording_of(Some(format!("item {}", notes[0].id)));
    for _ in 0..5 {
        stops.collect(ctx, 3).await;
    }
    site.assert_collected(&garbage, "six runs, each of three batches")
        .await;
}

/// `by` milliseconds pass on the database's clock, for all it has recorded and for the reading.
async fn time_passes(site: &Site, by: u64) {
    use corlith_db::sea_query::{Expr, Query};
    let ctx = site.ctx();
    let moved = i64::try_from(by).expect("a time");
    let revisions: Vec<(uuid::Uuid, Option<corlith_db::Timestamp>)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["id", "recorded_at"])
                .from("entity_revisions")
                .to_owned(),
        )
        .await
        .expect("read");
    for (id, at) in revisions {
        let Some(at) = at else { continue };
        let then = at.as_datetime() - chrono::TimeDelta::milliseconds(moved);
        ctx.db
            .execute(
                &Query::update()
                    .table("entity_revisions")
                    .value("recorded_at", corlith_db::Timestamp::saturating(then))
                    .and_where(Expr::col("id").eq(id))
                    .to_owned(),
            )
            .await
            .expect("moved");
    }
    let mut read = items_read(site).await;
    read["since"] = json!(read["since"].as_u64().expect("a time") - by);
    if let Some(late) = read["late"].as_object_mut() {
        late["began"] = json!(late["began"].as_u64().expect("a time") - by);
        if let Some(at) = late["after"]["at"].as_i64() {
            late["after"]["at"] = json!(at - moved * 1_000);
        }
    }
    store_items_read(site, &read).await;
}

async fn store_items_read(site: &Site, read: &Value) {
    site.ctx()
        .kv
        .namespace(name("media"))
        .set("file_uses_items", read)
        .await
        .expect("stored");
}

/// Fifty-ninth review AZ1: a save takes its time to commit, so its revision may appear behind the
/// place a stopped reading got to. The run that ends the reading finds it before it deletes.
#[corlith_db::test]
async fn az1_a_save_that_appears_behind_a_stopped_reading_is_read(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let (late, garbage) = (site.upload().await, site.upload().await);
    for _ in 0..50 {
        site.note(formatted("<p>Text.</p>")).await;
    }
    let stops = Stops::of(ctx);
    site.clock.advance(PAST_GRACE);
    assert!(stops.collect(ctx, 3).await, "stopped");
    assert!(
        items_read(&site).await["late"]["seen"]["count"]
            .as_u64()
            .expect("a number")
            >= 20,
        "the reading has a place"
    );
    // Recorded half an hour ago, committed now.
    note_from(&site, HOUR / 2, json!({ "body": split_by_a_tag(&late) })).await;
    forget_uses(&site).await;
    site.clock.advance(PAST_GRACE);
    assert!(!stops.collect(ctx, 100).await, "ended");
    site.assert_kept(&late, "a save that committed late").await;
    site.assert_collected(&garbage, "the same run collects")
        .await;
}

/// Fifty-ninth review AZ1: a reading that took several runs counts from when it began, so the next
/// one starts an hour before that and finds what committed after the last.
#[corlith_db::test]
async fn az1_the_next_reading_starts_an_hour_before_the_last_began(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let stops = Stops::of(ctx);
    for _ in 0..50 {
        site.note(formatted("<p>Text.</p>")).await;
    }
    assert!(stops.collect(ctx, 3).await, "stopped");
    time_passes(&site, 5 * HOUR).await;
    assert!(!stops.collect(ctx, 100).await, "ended");
    // Recorded half an hour before the reading began, committed only now.
    let late = site.upload().await;
    note_from(
        &site,
        5 * HOUR + HOUR / 2,
        json!({ "body": split_by_a_tag(&late) }),
    )
    .await;
    forget_uses(&site).await;
    site.collect().await;
    site.assert_kept(&late, "a save within the margin").await;
}

/// Fifty-ninth review AZ1: a database whose clock was set back records saves before the time the
/// last reading began; they are read all the same.
#[corlith_db::test]
async fn az1_saves_after_the_databases_clock_was_set_back_are_read(db: Db) {
    let site = Site::new(db).await;
    let mut read = items_read(&site).await;
    read["since"] = json!(read["since"].as_u64().expect("a time") + DAY);
    store_items_read(&site, &read).await;
    let file = site.upload().await;
    site.note(json!({ "body": split_by_a_tag(&file) })).await;
    forget_uses(&site).await;
    site.collect().await;
    site.assert_kept(&file, "a save after the clock was set back")
        .await;
}

/// Fifty-ninth review AZ1, AZ7: a site whose saves cannot be read as fast as they come says so.
#[corlith_db::test]
async fn az1_a_reading_a_day_behind_is_reported(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let behind = || async {
        corlith_kernel::warnings::standing(ctx)
            .await
            .iter()
            .any(|warning| warning.contains("has not been read in full"))
    };
    let stops = Stops::of(ctx);
    for _ in 0..50 {
        site.note(formatted("<p>Text.</p>")).await;
    }
    assert!(stops.collect(ctx, 3).await, "stopped");
    assert!(!behind().await, "it began only now");
    time_passes(&site, DAY + HOUR).await;
    assert!(behind().await, "a day later");
    assert!(!stops.collect(ctx, 100).await, "ended");
    assert!(!behind().await, "read");
}

/// Fifty-ninth review AZ2: one run lists every place that fails, and the reading stays before the
/// first; but it goes on past that only so far.
#[corlith_db::test]
async fn az2_every_place_that_fails_is_listed_within_bounds(db: Db) {
    use corlith_kernel::file_uses::PassLimits;
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let garbage = site.upload().await;
    let mut notes = Vec::new();
    for _ in 0..90 {
        notes.push(note_from(&site, DAY, formatted("<p>Text.</p>")).await);
    }
    let failing = |places: std::ops::Range<usize>| {
        notes[places]
            .iter()
            .map(|note| format!("item {}", note.id))
            .collect::<Vec<_>>()
    };
    let total = || async {
        corlith_kernel::file_uses::unreadable(ctx)
            .await
            .expect("read")
            .total
    };
    store_format(&site, rich(false)).await;
    let first_and_last = [failing(5..6), failing(85..86)].concat();
    ctx.media.uses().fail_recording_of(first_and_last.clone());
    site.collect().await;
    assert_eq!(
        corlith_kernel::file_uses::unreadable(ctx)
            .await
            .expect("read")
            .listed,
        first_and_last
    );
    assert!(
        items_read(&site).await["after"]["item"]
            .as_str()
            .expect("a place")
            < notes[5].id.to_string().as_str(),
        "the first that fails is still to be read"
    );
    // No further than this past the first.
    ctx.media.uses().limit_passes(PassLimits {
        look_on: 2,
        ..PassLimits::default()
    });
    site.collect().await;
    assert_eq!(total().await, 1, "the run ended before the last note");
    ctx.media.uses().limit_passes(PassLimits::default());
    // Nor past as many as are listed.
    ctx.media.uses().fail_recording_of(failing(5..80));
    site.collect().await;
    let found = total().await;
    assert!((20..=40).contains(&found), "{found} places failed");
    // On demand there is no time limit: every one is counted.
    let recorded = corlith_kernel::file_uses::record_existing(ctx)
        .await
        .expect("ran");
    assert_eq!(recorded.failed, 75);
    site.assert_kept(&garbage, "while a place fails").await;
    ctx.media.uses().fail_recording_of(None);
    site.collect().await;
    site.assert_collected(&garbage, "once none does").await;
}

/// Fifty-ninth review AZ2: a late save that cannot be read is not passed over either.
#[corlith_db::test]
async fn az2_a_late_save_that_fails_holds_the_reading(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let (file, garbage) = (site.upload().await, site.upload().await);
    let note = site.note(json!({ "body": split_by_a_tag(&file) })).await;
    forget_uses(&site).await;
    let failing = format!("item {}", note.id);
    ctx.media.uses().fail_recording_of(Some(failing.clone()));
    let since = items_read(&site).await["since"].clone();
    site.collect().await;
    assert_eq!(items_read(&site).await["since"], since);
    assert_eq!(
        corlith_kernel::file_uses::unreadable(ctx)
            .await
            .expect("read")
            .listed,
        vec![failing]
    );
    site.assert_kept(&garbage, "while a save fails").await;
    // However long it takes to repair.
    time_passes(&site, 5 * HOUR).await;
    ctx.media.uses().fail_recording_of(None);
    site.collect().await;
    site.assert_kept(&file, "a save that failed at first").await;
    site.assert_collected(&garbage, "once none does").await;
}

/// Fifty-ninth review AZ3: a first recording that goes on starts over where it must: with other
/// formats, and on demand, which is what an instance on older code beside this one asks for.
#[corlith_db::test]
async fn az3_a_first_recording_starts_over_with_other_formats_and_on_demand(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    let shown = site.upload().await;
    note_from(&site, DAY, json!({ "body": split_by_a_tag(&shown) })).await;
    let first = note_from(&site, DAY, json!({})).await;
    for _ in 0..50 {
        note_from(&site, DAY, formatted("<p>Text.</p>")).await;
    }
    let unmark = || async {
        ctx.kv
            .namespace(name("media"))
            .set("file_uses_recorded", &json!(3))
            .await
            .expect("marked by version 3");
    };
    unmark().await;
    let stops = Stops::of(ctx);
    site.clock.advance(PAST_GRACE);
    assert!(stops.collect(ctx, 2).await, "stopped");
    store_format(&site, rich(true)).await;
    assert!(!stops.collect(ctx, 100).await, "ended");
    site.assert_kept(&shown, "a link the format shows by now")
        .await;
    // On demand: older code saved an item this recording had read.
    let plain = site.upload().await;
    unmark().await;
    assert!(stops.collect(ctx, 2).await, "stopped");
    site.store_unrecorded(first.id, json!({ "link": format!("/files/{}", plain.id) }))
        .await;
    let recorded = corlith_kernel::file_uses::record_existing(ctx)
        .await
        .expect("recorded");
    assert!(recorded.entities >= 52, "{recorded:?}");
    site.collect_recorded_only().await;
    site.assert_kept(&plain, "a value older code stored").await;
}

/// Fifty-ninth review AZ4: an item whose revisions take more than one transaction counts as read
/// only when all of them were, wherever a run is stopped.
#[corlith_db::test]
async fn az4_an_item_is_read_again_revision_by_revision(db: Db) {
    an_item_in_parts(db, false, two_revisions()).await;
}

#[corlith_db::test]
async fn az4_an_item_is_read_again_by_its_size(db: Db) {
    an_item_in_parts(db, false, few_bytes()).await;
}

#[corlith_db::test]
async fn az4_an_item_is_recorded_first_revision_by_revision(db: Db) {
    an_item_in_parts(db, true, two_revisions()).await;
}

#[corlith_db::test]
async fn az4_an_item_is_recorded_first_by_its_size(db: Db) {
    an_item_in_parts(db, true, few_bytes()).await;
}

fn two_revisions() -> corlith_kernel::file_uses::PassLimits {
    corlith_kernel::file_uses::PassLimits {
        revisions: 2,
        ..Default::default()
    }
}

/// Fewer than any of the texts below takes: each is read alone.
fn few_bytes() -> corlith_kernel::file_uses::PassLimits {
    corlith_kernel::file_uses::PassLimits {
        bytes: 10,
        ..Default::default()
    }
}

async fn an_item_in_parts(db: Db, recording: bool, limits: corlith_kernel::file_uses::PassLimits) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    let (shown, garbage) = (site.upload().await, site.upload().await);
    let mut note = note_from(&site, DAY, formatted("<p>The first.</p>")).await;
    for revision in 0..6 {
        // Only the last but one names the file.
        let fields = if revision == 4 {
            json!({ "body": split_by_a_tag(&shown) })
        } else {
            formatted(&format!("<p>Revision {revision}.</p>"))
        };
        note = ctx
            .entity_access
            .update(&site.writer, note.id, note.revision_id, edit(fields))
            .await
            .expect("revised");
        recorded_at(
            &site,
            note.revision_id,
            -i64::try_from(DAY).expect("a time"),
        )
        .await;
    }
    note_from(&site, DAY, formatted("<p>Another.</p>")).await;
    if recording {
        ctx.kv
            .namespace(name("media"))
            .set("file_uses_recorded", &json!(3))
            .await
            .expect("marked by version 3");
    } else {
        read_with_these_formats(&site).await;
    }
    store_format(&site, rich(true)).await;
    ctx.media.uses().limit_passes(limits);
    let stops = Stops::of(ctx);
    site.clock.advance(PAST_GRACE);
    // One transaction to a run.
    let mut runs = 0;
    loop {
        assert!(stops.collect(ctx, 1).await, "stopped");
        assert!(is_stored(&site, &garbage).await, "read in part");
        runs += 1;
        assert!(runs < 60, "the reading does not get on");
        if items_read(&site).await["after"] == Value::Null {
            break;
        }
    }
    assert!(
        runs > 4,
        "{runs} runs: the revisions were not read in parts"
    );
    assert!(!stops.collect(ctx, 1_000).await, "ended");
    site.assert_kept(&shown, "what the last revision but one names")
        .await;
    site.assert_collected(&garbage, "a file nothing names")
        .await;
}

/// Fifty-ninth review AZ5: what was read with formats of before the present ones counts for
/// nothing, also when a reading with them was stopped part way.
#[corlith_db::test]
async fn az5_a_reading_stopped_with_other_formats_starts_over(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    let shown = site.upload().await;
    note_from(&site, DAY, json!({ "body": split_by_a_tag(&shown) })).await;
    for _ in 0..50 {
        note_from(&site, DAY, formatted("<p>Text.</p>")).await;
    }
    read_with_these_formats(&site).await;
    // A change that shows no link yet, and one that does once the first batch was read.
    let mut without_bold = rich(false);
    without_bold.policy.elements.remove("b");
    store_format(&site, without_bold).await;
    let stops = Stops::of(ctx);
    site.clock.advance(PAST_GRACE);
    assert!(stops.collect(ctx, 1).await, "stopped");
    assert!(items_read(&site).await["after"].is_object(), "part way");
    store_format(&site, rich(true)).await;
    assert!(!stops.collect(ctx, 100).await, "ended");
    site.assert_kept(&shown, "an item read with the formats of before")
        .await;
}

/// Fifty-ninth review AZ5: an item without formatted text of its own is read again when one of its
/// revisions holds some.
#[corlith_db::test]
async fn az5_a_revision_with_text_is_read_although_its_item_has_none(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    store_format(&site, rich(false)).await;
    let (shown, garbage) = (site.upload().await, site.upload().await);
    let note = note_from(&site, DAY, json!({ "body": split_by_a_tag(&shown) })).await;
    let emptied = ctx
        .entity_access
        .update(
            &site.writer,
            note.id,
            note.revision_id,
            edit(json!({ "body": null })),
        )
        .await
        .expect("emptied");
    recorded_at(
        &site,
        emptied.revision_id,
        -i64::try_from(DAY).expect("a time"),
    )
    .await;
    read_with_these_formats(&site).await;
    store_format(&site, rich(true)).await;
    site.collect().await;
    site.assert_kept(&shown, "what an earlier revision names")
        .await;
    site.assert_collected(&garbage, "a file nothing names")
        .await;
}

/// Fifty-ninth review AZ5: what was saved after a recording on demand began is read before the next
/// collection, however long after.
#[corlith_db::test]
async fn az5_a_save_after_a_recording_on_demand_is_read_again(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    corlith_kernel::file_uses::record_existing(ctx)
        .await
        .expect("recorded");
    time_passes(&site, 5 * HOUR).await;
    // Half an hour after it.
    let file = site.upload().await;
    note_from(
        &site,
        4 * HOUR + HOUR / 2,
        json!({ "body": split_by_a_tag(&file) }),
    )
    .await;
    forget_uses(&site).await;
    site.collect().await;
    site.assert_kept(&file, "a save after the recording").await;
}

/// Fifty-ninth review AZ5: what was saved while a reading of the items took several runs is read
/// at its end, also when it changed an item the reading had passed.
#[corlith_db::test]
async fn az5_a_save_between_two_runs_of_a_reading_is_read_again(db: Db) {
    a_save_between_two_runs(db, false).await;
}

/// The same in a first recording.
#[corlith_db::test]
async fn az5_a_save_between_two_runs_of_a_first_recording_is_read(db: Db) {
    a_save_between_two_runs(db, true).await;
}

async fn a_save_between_two_runs(db: Db, recording: bool) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let first = note_from(&site, DAY, formatted("<p>The first.</p>")).await;
    for _ in 0..50 {
        note_from(&site, DAY, formatted("<p>Text.</p>")).await;
    }
    if recording {
        ctx.kv
            .namespace(name("media"))
            .set("file_uses_recorded", &json!(3))
            .await
            .expect("marked by version 3");
    } else {
        let mut without_bold = rich(true);
        without_bold.policy.elements.remove("b");
        store_format(&site, without_bold).await;
    }
    let stops = Stops::of(ctx);
    site.clock.advance(PAST_GRACE);
    assert!(stops.collect(ctx, 1).await, "stopped");
    assert!(items_read(&site).await["after"].is_object(), "part way");
    time_passes(&site, 5 * HOUR).await;
    let file = site.upload().await;
    let saved = ctx
        .entity_access
        .update(
            &site.writer,
            first.id,
            first.revision_id,
            edit(json!({ "body": split_by_a_tag(&file) })),
        )
        .await
        .expect("saved");
    // Half an hour after the reading began.
    recorded_at(
        &site,
        saved.revision_id,
        -i64::try_from(4 * HOUR + HOUR / 2).expect("a time"),
    )
    .await;
    forget_uses(&site).await;
    site.clock.advance(PAST_GRACE);
    assert!(!stops.collect(ctx, 100).await, "ended");
    site.assert_kept(&file, "a save between the runs").await;
}

/// Fifty-ninth review AZ7: the warning is the same on every instance of the site, whichever ran the
/// collection: here one that never does.
#[corlith_db::test]
async fn az7_every_instance_shows_and_drops_the_warnings(db: Db) {
    let site = Site::new(db.clone()).await;
    let ctx = site.ctx();
    let note = note_from(&site, DAY, formatted("<p>Text.</p>")).await;
    let other = AppBuilder::testing(db)
        .settings(|settings| settings.cache.sync_interval_ms = 1)
        .build()
        .await
        .expect("builds");
    let health = || async {
        tokio::time::sleep(Duration::from_millis(20)).await;
        corlith_http::testing::TestClient::new(other.router())
            .get(corlith_kernel::HEALTH_PATH)
            .await
            .text()
    };
    assert!(!health().await.contains("no file is collected"));
    store_format(&site, rich(false)).await;
    ctx.media
        .uses()
        .fail_recording_of(Some(format!("item {}", note.id)));
    site.collect().await;
    let text = health().await;
    assert!(text.contains("text formats have changed"), "{text}");
    assert!(text.contains("could not be read"), "{text}");
    ctx.media.uses().fail_recording_of(None);
    site.collect().await;
    let text = health().await;
    assert!(!text.contains("no file is collected"), "{text}");
    // A first recording that takes several runs.
    ctx.kv
        .namespace(name("media"))
        .set("file_uses_recorded", &json!(3))
        .await
        .expect("marked by version 3");
    assert!(Stops::of(ctx).collect(ctx, 0).await, "stopped");
    let text = health().await;
    assert!(text.contains("are being recorded"), "{text}");
    site.collect().await;
    let text = health().await;
    assert!(!text.contains("no file is collected"), "{text}");
}

/// Fifty-ninth review AZ8: which saves are read again is decided by the database's clock. One by an
/// instance whose clock is far behind was not seen when the time in the revision's id decided.
#[corlith_db::test]
async fn az8_a_save_by_an_instance_with_a_wrong_clock_is_read_again(db: Db) {
    let site = Site::new(db).await;
    for days in [-3_i64, 3] {
        let file = site.upload().await;
        let moved = i128::from(days) * i128::from(DAY);
        let id = i128::try_from(uuid::Uuid::now_v7().as_u128() >> 80).expect("a time") + moved;
        let id = (u128::try_from(id).expect("a time") << 80)
            | (uuid::Uuid::now_v7().as_u128() & ((1 << 80) - 1));
        corlith_entity::with_next_revision_id(
            uuid::Uuid::from_u128(id),
            site.note(json!({ "body": split_by_a_tag(&file) })),
        )
        .await;
        forget_uses(&site).await;
        site.collect().await;
        site.assert_kept(&file, "a save with a wrong clock").await;
    }
}

/// Fifty-ninth review AZ8: a release from before the database's time was stored wrote revisions
/// without it. What one saves beside this one is found by the time in the id.
#[corlith_db::test]
async fn az8_a_save_without_a_time_is_read_again(db: Db) {
    use corlith_db::sea_query::{Expr, Query};
    let site = Site::new(db).await;
    let file = site.upload().await;
    let note = site.note(json!({ "body": split_by_a_tag(&file) })).await;
    site.ctx()
        .db
        .execute(
            &Query::update()
                .table("entity_revisions")
                .value("recorded_at", Option::<corlith_db::Timestamp>::None)
                .and_where(Expr::col("id").eq(note.revision_id))
                .to_owned(),
        )
        .await
        .expect("as an earlier release saves");
    forget_uses(&site).await;
    site.collect().await;
    site.assert_kept(&file, "a save by an earlier release")
        .await;
}

/// Fifty-ninth review AZ8: every collection looks for the late saves, so they are found through the
/// index over the time they were recorded at, not by reading every revision of the site.
#[corlith_db::test]
async fn az8_late_saves_are_found_through_their_index(db: Db) {
    use corlith_db::sea_query::Query;
    let site = Site::new(db.clone()).await;
    let ctx = site.ctx();
    let note = site.note(formatted("<p>Text.</p>")).await;
    let now = chrono::Utc::now();
    for batch in 0..10 {
        let mut insert = Query::insert();
        insert.into_table("entity_revisions").columns([
            "id",
            "entity_id",
            "title",
            "status",
            "fields",
            "log",
            "created_at",
            "recorded_at",
        ]);
        for row in 0..200 {
            let at = corlith_db::Timestamp::saturating(
                now - chrono::TimeDelta::minutes(batch * 200 + row),
            );
            insert.values_panic([
                uuid::Uuid::now_v7().into(),
                note.id.into(),
                "Note".into(),
                true.into(),
                json!({ "body": text("rich", &"<p>Text.</p>".repeat(20)) }).into(),
                "".into(),
                at.into(),
                at.into(),
            ]);
        }
        ctx.db.execute(&insert).await.expect("stored");
    }
    let since = corlith_db::Timestamp::saturating(now - chrono::TimeDelta::hours(2));
    // What its own upkeep does on a site: until then PostgreSQL guesses that there are a few rows.
    if db.dialect() == corlith_db::Dialect::Postgres {
        corlith_db::testing::execute_raw(&db, "ANALYZE entity_revisions")
            .await
            .expect("counted");
    }
    let statement = corlith_kernel::file_uses::late_saves_statement(since);
    let plan = corlith_db::testing::explain(&db, &statement)
        .await
        .expect("a plan");
    let text = format!("{plan:?}").to_lowercase();
    println!("PLAN {text}");
    assert!(text.contains("entity_revisions_recorded"), "{text}");
    for sorted in ["filesort", "temp b-tree", "sort key"] {
        assert!(!text.contains(sorted), "{text}");
    }
}

/// Fifty-ninth review AZ4: a save beside a long reading gets its turn between two transactions. On
/// SQLite it waits by asking for the write lock again and again, so a reading that took the lock
/// back at once would keep it out for seconds, and it would fail.
#[corlith_db::test]
async fn az4_a_save_beside_a_reading_gets_its_turn(db: Db) {
    use corlith_kernel::file_uses::PassLimits;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    let site = Site::new(db).await;
    let ctx = site.ctx().clone();
    let unit = "<p>Some <b>words</b> and <a href=\"/about\">a link</a>.</p>\n";
    for n in 0..20 {
        let body = format!("<p>{n}</p>{}", unit.repeat(400));
        site.note(json!({ "body": text("rich", &body) })).await;
    }
    ctx.media.uses().limit_passes(PassLimits {
        bytes: 1,
        ..PassLimits::default()
    });
    let transactions = Arc::new(AtomicU64::new(0));
    let counted = Arc::clone(&transactions);
    ctx.media.uses().pause_passes_at(Arc::new(move |point| {
        if point == corlith_kernel::file_uses::PassPoint::Items {
            counted.fetch_add(1, Ordering::SeqCst);
        }
        Box::pin(async {})
    }));
    let done = Arc::new(AtomicBool::new(false));
    let saves = {
        let (ctx, done, transactions) = (ctx.clone(), Arc::clone(&done), Arc::clone(&transactions));
        tokio::spawn(async move {
            let mut most = 0;
            while !done.load(Ordering::SeqCst) {
                let before = transactions.load(Ordering::SeqCst);
                ctx.kv
                    .namespace(name("beside"))
                    .set("saved", &json!(before))
                    .await
                    .expect("saved beside the reading");
                most = std::cmp::Ord::max(most, transactions.load(Ordering::SeqCst) - before);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            most
        })
    };
    corlith_kernel::file_uses::record_existing(&ctx)
        .await
        .expect("recorded");
    done.store(true, Ordering::SeqCst);
    let most = saves.await.expect("ended");
    let all = transactions.load(Ordering::SeqCst);
    assert!(all >= 40, "{all}: each value in a transaction of its own");
    assert!(most <= 8, "a save waited for {most} of {all} transactions");
}

/// The revision `revision` goes, as a trim or the end of its item takes it.
async fn remove_revision(site: &Site, revision: uuid::Uuid) {
    use corlith_db::sea_query::{Expr, Query};
    let removed = site
        .ctx()
        .db
        .execute(
            &Query::delete()
                .from_table("entity_revisions")
                .and_where(Expr::col("id").eq(revision))
                .to_owned(),
        )
        .await
        .expect("removed");
    assert_eq!(removed, 1);
}

/// 130 notes, the first 40 of them saved a second time. The first revisions of those.
async fn revised_notes(site: &Site) -> Vec<uuid::Uuid> {
    let mut first = Vec::new();
    for n in 0..130 {
        let note = site.note(formatted("<p>Text.</p>")).await;
        if n < 40 {
            site.ctx()
                .entity_access
                .update(
                    &site.writer,
                    note.id,
                    note.revision_id,
                    edit(formatted("<p>Text again.</p>")),
                )
                .await
                .expect("saved");
            first.push(note.revision_id);
        }
    }
    first
}

/// Sixty-second review BC1 (exploit): a revision removed between two runs sent a reading of several
/// runs back to its start. With one in each round nothing was collected any more.
#[corlith_db::test]
async fn bc1_revisions_removed_between_runs_do_not_keep_a_reading_from_ending(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let garbage = site.upload().await;
    let mut removable = revised_notes(&site).await.into_iter();
    let stops = Stops::of(ctx);
    site.clock.advance(PAST_GRACE);
    let mut runs = 1;
    while stops.collect(ctx, 3).await {
        remove_revision(&site, removable.next().expect("one more")).await;
        runs += 1;
        assert!(runs <= 12, "it does not end");
    }
    assert!(runs > 3, "{runs}: a reading of several runs");
    site.assert_collected(&garbage, "with a revision removed after each run")
        .await;
}

/// Sixty-second review BC1: a save that appears behind the place of a stopped reading is read also
/// where others went, however long ago it was recorded, and also when the run that looks for it is
/// stopped in turn.
#[corlith_db::test]
async fn bc1_a_save_that_appears_among_removed_ones_is_read(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let mut read = items_read(&site).await;
    read["since"] = json!(read["since"].as_u64().expect("a time") - DAY);
    store_items_read(&site, &read).await;
    let (late, garbage) = (site.upload().await, site.upload().await);
    let removable = revised_notes(&site).await;
    let stops = Stops::of(ctx);
    site.clock.advance(PAST_GRACE);
    assert!(stops.collect(ctx, 5).await, "stopped");
    // Its transaction was open for five hours.
    note_from(&site, 5 * HOUR, json!({ "body": split_by_a_tag(&late) })).await;
    remove_revision(&site, removable[0]).await;
    remove_revision(&site, removable[30]).await;
    forget_uses(&site).await;
    site.clock.advance(PAST_GRACE);
    let mut runs = 0;
    // Time for one of the parts that differ in each.
    while stops.collect(ctx, 3).await {
        assert!(is_stored(&site, &garbage).await, "not read to the end");
        runs += 1;
        assert!(runs < 12, "it does not end");
    }
    site.assert_kept(&late, "a save that committed late").await;
    site.assert_collected(&garbage, "the run that ends it collects")
        .await;
}

/// Sixty-second review BC1: what holds a reading is said as it is: a place that cannot be read, and
/// not that more is saved than the runs read.
#[corlith_db::test]
async fn bc1_the_warning_gives_the_cause(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let warning = || async {
        corlith_kernel::warnings::standing(ctx)
            .await
            .into_iter()
            .find(|warning| warning.contains("has not been read in full"))
            .expect("a warning")
    };
    let mut notes = Vec::new();
    for _ in 0..50 {
        notes.push(site.note(formatted("<p>Text.</p>")).await);
    }
    let failing = format!("item {}", notes[45].id);
    ctx.media.uses().fail_recording_of(Some(failing));
    site.collect().await;
    time_passes(&site, DAY + HOUR).await;
    let text = warning().await;
    assert!(text.contains("a stored place cannot be read"), "{text}");
    ctx.media.uses().fail_recording_of(None);
    // The last run that read places found none that fails, but did not get to the end.
    ctx.kv
        .namespace(name("media"))
        .delete("file_uses_unreadable")
        .await
        .expect("none fails");
    let text = warning().await;
    assert!(text.contains("none got to its end in its time"), "{text}");
}

/// One value in each transaction.
fn one_at_a_time() -> corlith_kernel::file_uses::PassLimits {
    corlith_kernel::file_uses::PassLimits {
        bytes: 1,
        ..corlith_kernel::file_uses::PassLimits::default()
    }
}

/// How many parts the stopped reading of the late saves is stored in.
async fn parts_of_a_reading(site: &Site) -> usize {
    let read = items_read(site).await;
    read["late"]["parts"].as_array().map_or(0, Vec::len)
}

/// 45 notes, read one by one in runs of twelve, of which the first was removed once it was read, up
/// to a run that is stopped where it reads their part again: twenty notes, more than a run reads.
async fn stopped_in_a_part_read_again(site: &Site, stops: &Stops) {
    let ctx = site.ctx();
    let mut notes = Vec::new();
    for _ in 0..45 {
        notes.push(site.note(formatted("<p>Text.</p>")).await);
    }
    ctx.media.uses().limit_passes(one_at_a_time());
    site.clock.advance(PAST_GRACE);
    assert!(stops.collect(ctx, 12).await, "stopped");
    remove_revision(site, notes[0].revision_id).await;
    let mut runs = 1;
    // Two parts of twenty are closed; a third is there once one of them is read again in part.
    while parts_of_a_reading(site).await < 3 {
        assert!(stops.collect(ctx, 12).await, "stopped");
        runs += 1;
        assert!(runs < 12, "no part is kept as read again in part");
    }
}

/// Sixty-seventh review BH2 (exploit): a part of a reading that takes longer to read again than a
/// run lasts was begun anew by each run, so one removed revision held collection for good. How far it
/// was read again is kept; and what appears there after that is still found.
#[corlith_db::test]
async fn bh2_a_part_that_takes_several_runs_to_read_again_is_read(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let (late, garbage) = (site.upload().await, site.upload().await);
    let stops = Stops::of(ctx);
    stopped_in_a_part_read_again(&site, &stops).await;
    // Recorded before all others and committed now, where the part was read again already.
    note_from(&site, HOUR / 2, json!({ "body": split_by_a_tag(&late) })).await;
    forget_uses(&site).await;
    site.clock.advance(PAST_GRACE);
    let mut runs = 0;
    while stops.collect(ctx, 12).await {
        assert!(is_stored(&site, &garbage).await, "not read to the end");
        runs += 1;
        assert!(runs < 12, "it does not end");
    }
    site.assert_kept(&late, "a save that committed late").await;
    site.assert_collected(&garbage, "the run that ends it collects")
        .await;
}

/// BH2: each run stopped in a part leaves one more, and they are joined before they are too many to
/// be stored.
#[corlith_db::test]
async fn bh2_parts_left_by_stopped_runs_are_joined(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let garbage = site.upload().await;
    let stops = Stops::of(ctx);
    stopped_in_a_part_read_again(&site, &stops).await;
    let mut read = items_read(&site).await;
    let parts = read["late"]["parts"].as_array_mut().expect("parts");
    let nil = uuid::Uuid::nil();
    let empty = json!({ "last": { "at": null, "id": nil }, "seen": { "count": 0, "ids": nil } });
    parts.splice(0..0, std::iter::repeat_n(empty, 200));
    store_items_read(&site, &read).await;
    assert!(stops.collect(ctx, 6).await, "stopped");
    let left = parts_of_a_reading(&site).await;
    assert!(left < 128, "{left} parts");
    site.collect().await;
    site.assert_collected(&garbage, "the reading goes on").await;
}

/// Sixty-seventh review BH3: a place that failed once and was read since, or that is gone, is no
/// longer named, although no run gets to its end.
#[corlith_db::test]
async fn bh3_a_place_read_since_is_not_named_as_the_cause(db: Db) {
    use corlith_db::sea_query::{Expr, Query};
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let mut notes = Vec::new();
    for _ in 0..45 {
        notes.push(site.note(formatted("<p>Text.</p>")).await);
    }
    plugin_record_at(ctx, "one", json!({ "n": 1 })).await;
    ctx.kv
        .namespace(name("shop"))
        .set("entry", &json!("a value"))
        .await
        .expect("stored");
    ctx.media.uses().limit_passes(one_at_a_time());
    let stops = Stops::of(ctx);
    let failing = |place: usize| format!("item {}", notes[place].id);
    let listed = || async {
        let found = corlith_kernel::file_uses::unreadable(ctx).await;
        let found = found.expect("read");
        assert!(found.total == 0 || !found.listed.is_empty());
        found.listed
    };
    let list = |places: Vec<String>| async move {
        ctx.kv
            .namespace(name("media"))
            .set(
                "file_uses_unreadable",
                &json!({ "total": places.len(), "listed": places }),
            )
            .await
            .expect("stored");
    };
    ctx.media.uses().fail_recording_of([failing(0)]);
    assert!(!stops.collect(ctx, 1_000).await, "ended");
    assert_eq!(listed().await, [failing(0)]);
    // Read again, it is the cause no more.
    ctx.media.uses().fail_recording_of(None);
    assert!(stops.collect(ctx, 2).await, "stopped");
    assert_eq!(listed().await, [""; 0]);
    time_passes(&site, DAY + HOUR).await;
    let warnings = corlith_kernel::warnings::standing(ctx).await;
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("none got to its end in its time")),
        "{warnings:?}"
    );
    // One that no run got to since stays named.
    list(vec![failing(0), failing(44)]).await;
    assert!(stops.collect(ctx, 2).await, "stopped");
    assert_eq!(listed().await, [failing(0), failing(44)]);
    // One that is gone does not: an item, a plugin's record and an entry.
    for table in ["entity_revisions", "entities"] {
        let id = if table == "entities" {
            "id"
        } else {
            "entity_id"
        };
        ctx.db
            .execute(
                &Query::delete()
                    .from_table(table)
                    .and_where(Expr::col(id).eq(notes[44].id))
                    .to_owned(),
            )
            .await
            .expect("removed");
    }
    let record = "plugin_record:shop:things:gone".to_owned();
    let entry = corlith_entity::kv_holder("shop", "nothing");
    list(vec![failing(20), failing(44), record, entry]).await;
    assert!(stops.collect(ctx, 2).await, "stopped");
    assert_eq!(listed().await, [failing(20)]);
    // What this run found stands, whatever an earlier one listed is read behind it.
    let fails = corlith_entity::kv_holder("shop", "entry");
    ctx.media.uses().fail_recording_of([fails.clone()]);
    list(vec!["plugin_record:shop:things:one".to_owned()]).await;
    assert!(stops.collect(ctx, 2).await, "stopped");
    assert_eq!(listed().await, [fails]);
}

/// Sixty-second review BC2 (exploit): a database clock set back by more than an hour, a save, and no
/// reading for longer than an hour after it. The save was recorded before the time the next reading
/// began at.
#[corlith_db::test]
async fn bc2_a_save_long_after_the_clock_was_set_back_is_read(db: Db) {
    let site = Site::new(db).await;
    let mut read = items_read(&site).await;
    read["since"] = json!(read["since"].as_u64().expect("a time") + HOUR);
    store_items_read(&site, &read).await;
    let (file, garbage) = (site.upload().await, site.upload().await);
    note_from(
        &site,
        HOUR + HOUR / 2,
        json!({ "body": split_by_a_tag(&file) }),
    )
    .await;
    forget_uses(&site).await;
    site.collect().await;
    site.assert_kept(&file, "a save after the clock was set back")
        .await;
    site.assert_collected(&garbage, "the same run collects")
        .await;
    // The reading counts by the new clock.
    let since = items_read(&site).await["since"].as_u64().expect("a time");
    let now = u64::try_from(uuid::Uuid::now_v7().as_u128() >> 80).expect("a time");
    assert!(since < now + HOUR / 2, "{since} is ahead of {now}");
}

/// Sixty-second review BC2: a clock that was set back is noticed once. A site that takes several runs
/// to read again gets to the end.
#[corlith_db::test]
async fn bc2_after_the_clock_was_set_back_the_reading_goes_on_from_run_to_run(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let garbage = site.upload().await;
    for _ in 0..90 {
        note_from(&site, DAY, formatted("<p>Text.</p>")).await;
    }
    let mut read = items_read(&site).await;
    read["since"] = json!(read["since"].as_u64().expect("a time") + DAY);
    store_items_read(&site, &read).await;
    let stops = Stops::of(ctx);
    site.clock.advance(PAST_GRACE);
    assert!(stops.collect(ctx, 3).await, "the first run is stopped");
    assert!(items_read(&site).await["after"].is_object(), "part way");
    for _ in 0..5 {
        stops.collect(ctx, 3).await;
    }
    site.assert_collected(&garbage, "six runs, each of three batches")
        .await;
}

/// Sixty-second review BC2: the clock was set back after a run that was stopped before it got to the
/// late saves. The time of the last reading is behind the clock again; when that run began is not.
#[corlith_db::test]
async fn bc2_a_run_stopped_early_still_shows_that_the_clock_was_set_back(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let file = site.upload().await;
    // The last reading began a minute ago, and this save was recorded two hours ago.
    time_passes(&site, HOUR / 60).await;
    note_from(&site, 2 * HOUR, json!({ "body": split_by_a_tag(&file) })).await;
    forget_uses(&site).await;
    let held = Arc::new(tokio::sync::Notify::new());
    let hold = Arc::new(std::sync::atomic::AtomicBool::new(true));
    {
        let (held, hold) = (Arc::clone(&held), Arc::clone(&hold));
        ctx.media.uses().pause_passes_at(Arc::new(move |point| {
            let held = Arc::clone(&held);
            let stop = point == corlith_kernel::file_uses::PassPoint::Configuration
                && hold.load(std::sync::atomic::Ordering::SeqCst);
            Box::pin(async move {
                if stop {
                    held.notify_one();
                    std::future::pending::<()>().await;
                }
            })
        }));
    }
    let run = {
        let ctx = ctx.clone();
        tokio::spawn(async move { corlith_kernel::file_uses::collect(&ctx).await })
    };
    reached(&held).await;
    run.abort();
    let _ = run.await;
    hold.store(false, std::sync::atomic::Ordering::SeqCst);
    let mut read = items_read(&site).await;
    let clock = read["clock"].as_u64().expect("the clock as the run began");
    assert!(clock > read["since"].as_u64().expect("a time"));
    // As if the clock had been set back by three hours between that run and the save.
    read["clock"] = json!(clock + 3 * HOUR);
    store_items_read(&site, &read).await;
    site.collect().await;
    site.assert_kept(&file, "a save after the clock was set back")
        .await;
}

/// Sixty-second review BC2: the clock is set back while a run is under way, after it looked.
#[corlith_db::test]
async fn bc2_a_clock_set_back_during_a_run_hides_no_save(db: Db) {
    let site = Arc::new(Site::new(db).await);
    let ctx = site.ctx();
    let file = site.upload().await;
    let save = Arc::new(std::sync::Mutex::new(Some(
        json!({ "body": split_by_a_tag(&file) }),
    )));
    {
        let (site, save) = (Arc::downgrade(&site), Arc::clone(&save));
        ctx.media.uses().pause_passes_at(Arc::new(move |point| {
            let fields = (point == corlith_kernel::file_uses::PassPoint::Configuration)
                .then(|| save.lock().expect("not poisoned").take())
                .flatten();
            let site = site.upgrade();
            Box::pin(async move {
                if let (Some(site), Some(fields)) = (site, fields) {
                    let mut read = items_read(&site).await;
                    read["since"] = json!(read["since"].as_u64().expect("a time") + DAY);
                    store_items_read(&site, &read).await;
                    site.note(fields).await;
                    forget_uses(&site).await;
                    site.clock.advance(PAST_GRACE);
                }
            })
        }));
    }
    site.collect().await;
    assert!(save.lock().expect("not poisoned").is_none(), "saved");
    site.assert_kept(&file, "a save after the clock was set back")
        .await;
}

/// Sixty-second review BC3: a late save larger than a transaction may hold is read alone. It does
/// not end the reading, which would hide it and all behind it.
#[corlith_db::test]
async fn bc3_late_saves_larger_than_a_transaction_are_read(db: Db) {
    let site = Site::new(db).await;
    let (file, garbage) = (site.upload().await, site.upload().await);
    site.note(formatted("<p>Text.</p>")).await;
    site.note(json!({ "body": split_by_a_tag(&file) })).await;
    forget_uses(&site).await;
    site.ctx()
        .media
        .uses()
        .limit_passes(corlith_kernel::file_uses::PassLimits {
            bytes: 10,
            ..Default::default()
        });
    site.collect().await;
    site.assert_kept(&file, "a save behind a large one").await;
    site.assert_collected(&garbage, "the same run collects")
        .await;
}

/// Sixty-second review BC3: a first recording stopped with some formats is not gone on with under
/// others. When the first ones came back, the record would count as whole although its second part
/// was read with the others.
#[corlith_db::test]
async fn bc3_a_first_recording_is_whole_only_with_one_set_of_formats(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    for _ in 0..50 {
        note_from(&site, DAY, formatted("<p>Text.</p>")).await;
    }
    let (shown, garbage) = (site.upload().await, site.upload().await);
    // The last item, by its id as by its save.
    note_from(&site, DAY, json!({ "body": split_by_a_tag(&shown) })).await;
    forget_uses(&site).await;
    ctx.kv
        .namespace(name("media"))
        .set("file_uses_recorded", &json!(3))
        .await
        .expect("marked by version 3");
    store_format(&site, rich(true)).await;
    let stops = Stops::of(ctx);
    assert!(stops.collect(ctx, 1).await, "stopped");
    assert!(items_read(&site).await["after"].is_object(), "part way");
    store_format(&site, rich(false)).await;
    // Within the grace period: this run collects nothing.
    assert!(!stops.collect(ctx, 100).await, "recorded");
    store_format(&site, rich(true)).await;
    site.collect().await;
    site.assert_kept(&shown, "a link the format shows again")
        .await;
    site.assert_collected(&garbage, "the same run collects")
        .await;
}

/// Every point the passes of one collection run come by.
async fn points_of_a_run(site: &Site) -> Vec<corlith_kernel::file_uses::PassPoint> {
    let points = Arc::new(std::sync::Mutex::new(Vec::new()));
    let noted = Arc::clone(&points);
    site.ctx()
        .media
        .uses()
        .pause_passes_at(Arc::new(move |point| {
            noted.lock().expect("not poisoned").push(point);
            Box::pin(async {})
        }));
    site.collect().await;
    let points = points.lock().expect("not poisoned");
    points.clone()
}

/// Sixty-second review BC4: every transaction gives way to other writers, also one that found
/// nothing to record. (What that does for a save on SQLite:
/// `az4_a_save_beside_a_reading_gets_its_turn`.)
#[corlith_db::test]
async fn bc4_a_transaction_that_records_nothing_gives_way(db: Db) {
    use corlith_kernel::file_uses::PassPoint;
    let site = Site::new(db).await;
    let points = points_of_a_run(&site).await;
    let gave_way = points.iter().filter(|p| **p == PassPoint::GaveWay).count();
    // Configuration and key/value entries, each once with rows and once with none left; working
    // copies and redirects, of which there are none.
    assert!(gave_way >= 6, "{points:?}");
}

/// Sixty-second review BC4, BC5: late saves without formatted text have nothing to record, so their
/// reading takes no write lock, which on SQLite is every writer's.
#[corlith_db::test]
async fn bc4_late_saves_with_nothing_to_record_take_no_lock(db: Db) {
    use corlith_kernel::file_uses::{PassLimits, PassPoint};
    let site = Site::new(db).await;
    for _ in 0..30 {
        site.note(json!({})).await;
    }
    site.ctx().media.uses().limit_passes(PassLimits {
        bytes: 1,
        ..PassLimits::default()
    });
    let points = points_of_a_run(&site).await;
    let first = points.iter().position(|p| *p == PassPoint::Items);
    let batches = &points[first.expect("late saves were read")..];
    assert!(batches.len() >= 30, "{points:?}");
    assert!(!batches.contains(&PassPoint::GaveWay), "{points:?}");
}

/// Sixty-second review BC7: the check of the site's health answers in time, with the status of the
/// database, where the stored warnings do not come; and however many ask, one question is put.
#[corlith_db::test]
async fn bc7_the_health_check_does_not_wait_for_the_stored_warnings(db: Db) {
    use std::sync::atomic::{AtomicU32, Ordering};
    let site = Site::new(db).await;
    let ctx = site.ctx();
    ctx.warnings.note("noticed", "noticed by this process");
    let asked = Arc::new(AtomicU32::new(0));
    let counted = Arc::clone(&asked);
    ctx.media.uses().pause_passes_at(Arc::new(move |point| {
        let holds = point == corlith_kernel::file_uses::PassPoint::Warnings;
        if holds {
            counted.fetch_add(1, Ordering::SeqCst);
        }
        Box::pin(async move {
            if holds {
                std::future::pending::<()>().await;
            }
        })
    }));
    let router = site.app.router();
    let start = std::time::Instant::now();
    for _ in 0..5 {
        let answer = corlith_http::testing::TestClient::new(router.clone())
            .get(corlith_kernel::HEALTH_PATH)
            .await;
        assert_eq!(answer.status, StatusCode::OK);
        let text = answer.text();
        assert!(text.contains("noticed by this process"), "{text}");
    }
    assert!(start.elapsed() < Duration::from_secs(10), "it waited");
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}

/// Sixty-second review BC8: revisions without a time are read up to the last there is, too: an
/// earlier release that saves all the while does not keep a run from ending.
#[corlith_db::test]
async fn bc8_saves_without_a_time_do_not_keep_a_reading_from_ending(db: Db) {
    use corlith_db::sea_query::{Expr, Query};
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    let site = Arc::new(Site::new(db).await);
    let ctx = site.ctx();
    let garbage = site.upload().await;
    let save = |site: Arc<Site>| async move {
        let note = site.note(formatted("<p>Text.</p>")).await;
        site.ctx()
            .db
            .execute(
                &Query::update()
                    .table("entity_revisions")
                    .value("recorded_at", Option::<corlith_db::Timestamp>::None)
                    .and_where(Expr::col("id").eq(note.revision_id))
                    .to_owned(),
            )
            .await
            .expect("as an earlier release saves");
    };
    save(Arc::clone(&site)).await;
    let left = Arc::new(AtomicU32::new(40));
    {
        let (site, left) = (Arc::downgrade(&site), Arc::clone(&left));
        ctx.media.uses().pause_passes_at(Arc::new(move |point| {
            let site = site.upgrade().filter(|_| {
                point == corlith_kernel::file_uses::PassPoint::Items
                    && left
                        .try_update(SeqCst, SeqCst, |left| left.checked_sub(1))
                        .is_ok()
            });
            Box::pin(async move {
                if let Some(site) = site {
                    save(site).await;
                }
            })
        }));
    }
    site.collect().await;
    site.assert_collected(&garbage, "a run beside steady saves")
        .await;
    assert!(
        left.load(SeqCst) > 20,
        "the run read on for as long as there were saves"
    );
}
