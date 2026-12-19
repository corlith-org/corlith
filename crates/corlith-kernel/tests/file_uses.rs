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
                }))
                .expect("media settings");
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
            .create_subtype(&Actor::operator(), subtype)
            .await
            .expect("subtype");
        governance::create_role(
            ctx,
            &Actor::operator(),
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

    async fn upload(&self) -> FileRecord {
        self.ctx()
            .media
            .upload(
                self.ctx(),
                &self.writer,
                &Actor::principal(&self.writer),
                None,
                NewUpload {
                    filename: "picture.png".to_owned(),
                    declared_type: None,
                    visibility: Visibility::Public,
                },
                &png(self
                    .shades
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst))[..],
            )
            .await
            .expect("uploaded")
    }

    async fn note(&self, fields: Value) -> corlith_entity::Entity {
        self.ctx()
            .entity_access
            .create(&self.writer, name("content"), name("note"), edit(fields))
            .await
            .expect("note")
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

    /// `file` was collected. (The site's own collection schedule may run beside the test's
    /// collections, so what one run collected is not counted.)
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
        let anonymous = ctx.access.principal_for(None).await.expect("anonymous");
        let response = ctx
            .media
            .serve(
                ctx,
                &anonymous,
                file.id,
                &Method::GET,
                &HeaderMap::new(),
                None,
            )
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
    corlith_kernel::paths::create_menu(ctx, &Actor::operator(), "nav", "Navigation")
        .await
        .expect("menu");
    corlith_kernel::paths::save_menu(
        ctx,
        &Actor::operator(),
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
        &Actor::operator(),
        None,
        "/leaflet",
        &format!("/files/{}", file.id),
        302,
    )
    .await
    .expect("redirect");
    site.collect().await;
    site.assert_kept(&file, "a file a redirect leads to").await;
    corlith_kernel::paths::delete_redirect(ctx, &Actor::operator(), redirect.id)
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

/// The tripwire: every text and JSON column of every table is classified in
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
    assert!(
        unreadable.is_empty(),
        "raw migration steps that create a table or add a column cannot be read here; use \
         the schema's steps: {unreadable:?}"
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
