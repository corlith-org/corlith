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

    /// Another account, with a role of its own holding `permissions`.
    async fn account(&self, username: &str, permissions: &[&str]) -> Principal {
        let ctx = self.ctx();
        governance::create_role(
            ctx,
            &Actor::operator(),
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

    /// `deleter` deletes `file` through the library, as the library's delete button does.
    async fn delete(&self, deleter: &Principal, file: &FileRecord) -> corlith_core::Result<()> {
        self.ctx()
            .media
            .delete(self.ctx(), deleter, &Actor::principal(deleter), file.id)
            .await
            .map(drop)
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
    let old = site.upload_as(&ada, Visibility::Public).await;
    let new = site.upload_as(&ada, Visibility::Public).await;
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
    site.assert_kept(&new, "the portrait the card shows").await;
}

/// `principal`'s actor from a session that has just confirmed who it is.
fn stepped_up(principal: &Principal) -> Actor {
    Actor::principal(principal).from_origin(governance::Origin {
        ip: None,
        session: Some("0123456789abcdef".to_owned()),
        stepped_up: true,
        bearer: governance::Bearer::Session,
    })
}

/// Y1 (erasure): a person asks for their photo to be removed, and items, a revision, a
/// working copy and the site's configuration name it. Before, no path could delete it. An
/// administrator holding `media.purge` erases it — behind the step-up, audited with what named
/// it — and every reader copes: the bytes and renditions are gone and not served, the items
/// load without it, the revision that named it is restored without it, and the item is saved
/// again as it is.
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
    let usage = ctx
        .media
        .usage(ctx, &purger, photo.id)
        .await
        .expect("what names it");
    // The field and the document; the two revisions, which this purger may not read, only as
    // places that keep the file.
    let kinds: Vec<(&str, bool)> = usage.iter().map(|place| (place.kind, place.live)).collect();
    assert!(
        kinds.contains(&("field", true))
            && kinds.contains(&("configuration", true))
            && kinds
                .iter()
                .filter(|kind| **kind == ("hidden", false))
                .count()
                == 2
            && kinds.len() == 4,
        "the purger is shown what names the file first: {usage:?}"
    );
    // Not without the step-up, not without the permission.
    let refused = ctx
        .media
        .purge(ctx, &purger, &Actor::principal(&purger), photo.id)
        .await;
    assert!(
        matches!(&refused, Err(corlith_core::Error::Validation(errors)) if !errors.get(governance::STEP_UP_FIELD).is_empty()),
        "a session that has not confirmed who it is: {refused:?}"
    );
    let refused = ctx
        .media
        .purge(ctx, &site.writer, &stepped_up(&site.writer), photo.id)
        .await;
    assert!(
        matches!(refused, Err(corlith_core::Error::AccessDenied(_))),
        "media.purge is needed"
    );
    assert!(
        !ctx.media
            .files()
            .find(&[photo.id])
            .await
            .expect("read")
            .is_empty()
    );
    ctx.media
        .purge(ctx, &purger, &stepped_up(&purger), photo.id)
        .await
        .expect("erased");
    // Gone, with what named it.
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
    // Audited, with what named it.
    let administrator = Principal {
        is_admin: true,
        ..Principal::anonymous(Vec::<String>::new())
    };
    let records = governance::audit_log_for(
        ctx,
        &administrator,
        &governance::AuditQuery {
            search: Some(photo.id.to_string()),
            limit: 10,
            ..governance::AuditQuery::default()
        },
    )
    .await
    .expect("audit")
    .entries;
    let completed = records
        .iter()
        .find(|entry| entry.action == "media.purge" && entry.summary["phase"] == json!("completed"))
        .expect("the purge is audited");
    assert!(completed.summary["named_by"]["fields"].as_u64() >= Some(1));
    // The item still loads, without the file; its page lists no file.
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
    // Saving the item as it is, and restoring the revision that named the file, both succeed.
    let saved = ctx
        .entity_access
        .update(
            &site.writer,
            second.id,
            second.revision_id,
            edit(json!({ "cover": { "file_id": photo.id, "alt": "Still grey" }, "body": text("rich", "<p>Kept.</p>") })),
        )
        .await
        .expect("an item whose file was erased is saved again");
    ctx.entity_access
        .revert(&site.writer, saved.id, first.revision_id)
        .await
        .expect("the revision that named the erased file is restored without it");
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
    held.notified().await;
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
        &Actor::operator(),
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
        &Actor::operator(),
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
    held.notified().await;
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
