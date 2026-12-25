//! Exploit tests for the sixteenth security review, kernel side, on every backend. Each test
//! failed against the code the review read (`aa28ea8`) and passes with its fix
//! (docs/AGENTS.md rule 11).

use corlith_auth::{NewRole, NewUser, Principal, User};
use corlith_core::{Error, Identifier};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_db::{Backend, Db, Dialect, frag};
use corlith_entity::{Entity, EntityData, FieldDefinition, Subtype};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::host::KernelHost;
use corlith_kernel::media::NewUpload;
use corlith_kernel::search;
use corlith_kernel::stages::items::{MoveRequest, Version};
use corlith_kernel::stages::{self, StageSet};
use corlith_kernel::subtype_rename;
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use corlith_media::{FileRecord, Visibility};
use corlith_plugin::Host;
use corlith_search::document::Document;
use corlith_search::index::{Candidates, NativeIndex, Scope, SearchIndex};
use corlith_search::text::Terms;
use serde_json::{Value, json};

const PASSWORD: &str = "correct horse battery staple";

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

/// Uploads of PNG files, on `clock` (collection waits out the default grace period of that
/// clock; `media.gc_grace_secs` has a lower bound: thirty-second review Y2).
async fn app_on(db: Db, clock: std::sync::Arc<corlith_cache::ManualClock>) -> App {
    AppBuilder::testing(db)
        .clock(clock)
        .settings(|settings| {
            settings.media = serde_json::from_value(json!({
                "upload": { "max_bytes": 64 * 1024, "allowed_types": ["image/png"] },
            }))
            .expect("media settings");
        })
        .build()
        .await
        .expect("builds")
}

/// Uploads of PNG files.
async fn app(db: Db) -> App {
    app_on(db, corlith_cache::ManualClock::fixed()).await
}

async fn role(ctx: &AppContext, role: &str, permissions: &[&str]) {
    governance::create_role(
        ctx,
        &Actor::testing_operator(),
        NewRole {
            name: role.to_owned(),
            label: role.to_owned(),
            position: 0,
            is_admin: false,
        },
    )
    .await
    .expect("role");
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            role,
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

fn editorial(subtype: &str) -> StageSet {
    serde_json::from_value(json!({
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
        "subtypes": [subtype]
    }))
    .expect("a stage set")
}

fn edit(title: &str, published: bool, fields: Value) -> EntityEdit {
    let Value::Object(fields) = fields else {
        panic!("fields are an object");
    };
    EntityEdit {
        title: title.to_owned(),
        published,
        fields,
    }
}

/// A content type `subtype` (a text `body` and an image `cover`) in the editorial set; a
/// writer (edits, uploads, submits) and a publisher (publishes, not their own work).
struct Site {
    ctx: AppContext,
    subtype: String,
    writer: User,
    publisher: User,
}

impl Site {
    async fn new(ctx: AppContext, subtype: &str) -> Self {
        ctx.entity_access
            .create_subtype(
                &Actor::testing_operator(),
                Subtype::new(name("content"), name(subtype), "Report")
                    .with_field(FieldDefinition::new(name("body"), "Body", name("text")))
                    .with_field(FieldDefinition::new(name("cover"), "Cover", name("image"))),
            )
            .await
            .expect("subtype");
        stages::config::save(&ctx, &Actor::testing_operator(), editorial(subtype), true)
            .await
            .expect("stage set");
        let base = [
            "admin.access".to_owned(),
            format!("content.{subtype}.create"),
            format!("content.{subtype}.edit_any"),
            "content.view_published".to_owned(),
            "content.view_unpublished".to_owned(),
        ];
        let mut writer: Vec<String> = base.to_vec();
        writer.extend(["stage_move.editorial.submit".into(), "media.upload".into()]);
        let writer: Vec<&str> = writer.iter().map(String::as_str).collect();
        role(&ctx, "writer", &writer).await;
        let mut publisher: Vec<String> = base.to_vec();
        publisher.push("stage_move.editorial.publish".into());
        let publisher: Vec<&str> = publisher.iter().map(String::as_str).collect();
        role(&ctx, "publisher", &publisher).await;
        let writer = user(&ctx, "wanda", &["writer"]).await;
        let publisher = user(&ctx, "pete", &["publisher"]).await;
        Self {
            ctx,
            subtype: subtype.to_owned(),
            writer,
            publisher,
        }
    }

    async fn as_user(&self, user: &User) -> Principal {
        self.ctx
            .access
            .principal_for(Some(user.id))
            .await
            .expect("principal")
    }

    async fn row(&self, id: uuid::Uuid) -> Entity {
        self.ctx.entities.get_raw(id).await.expect("row")
    }

    /// `entity`'s latest version moved by `who`.
    async fn move_item(&self, who: &User, entity: &Entity, mv: &str) -> Result<Entity, Error> {
        let row = self.row(entity.id).await;
        self.ctx
            .entity_access
            .make_move(
                &self.as_user(who).await,
                row.id,
                row.latest_revision_id(),
                Version::Latest,
                &MoveRequest::new(mv, ""),
            )
            .await
    }

    /// An item written and submitted by the writer, published by the publisher.
    async fn published(&self, title: &str) -> Entity {
        let writer = self.as_user(&self.writer).await;
        let draft = self
            .ctx
            .entity_access
            .create(
                &writer,
                name("content"),
                name(&self.subtype),
                edit(title, false, json!({ "body": "live" })),
            )
            .await
            .expect("draft");
        self.move_item(&self.writer, &draft, "submit")
            .await
            .expect("submit");
        self.move_item(&self.publisher, &draft, "publish")
            .await
            .expect("publish")
    }
}

fn png() -> Vec<u8> {
    // A valid 1x1 grey PNG.
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let chunk = |out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
        out.extend((u32::try_from(data.len()).expect("small")).to_be_bytes());
        let mut crc_input = kind.to_vec();
        crc_input.extend(data);
        out.extend(kind);
        out.extend(data);
        out.extend(crc32(&crc_input).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend(1_u32.to_be_bytes());
    ihdr.extend(1_u32.to_be_bytes());
    ihdr.extend([8, 0, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    // zlib: stored block of the one scanline (filter 0, one grey byte).
    let raw = [0_u8, 0x80];
    let mut idat = vec![0x78, 0x01, 0x01, 0x02, 0x00, 0xfd, 0xff];
    idat.extend(raw);
    let adler = {
        let (mut a, mut b) = (1_u32, 0_u32);
        for byte in raw {
            a = (a + u32::from(byte)) % 65521;
            b = (b + a) % 65521;
        }
        (b << 16) | a
    };
    idat.extend(adler.to_be_bytes());
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}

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

async fn upload(ctx: &AppContext, who: &Principal) -> FileRecord {
    ctx.media
        .upload(
            ctx,
            who,
            &Actor::principal(who),
            None,
            NewUpload {
                filename: "cover.png".to_owned(),
                declared_type: None,
                visibility: Visibility::Public,
            },
            png().as_slice(),
        )
        .await
        .expect("uploaded")
}

// -- G1 -------------------------------------------------------------------------------------

/// G1: renaming a staged content type took it out of its stage set (the set still named the
/// old subtype): anyone with the type's ordinary permissions published directly, with no move
/// and no review.
#[corlith_db::test]
async fn g1_renaming_a_staged_type_keeps_its_stages(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone(), "report").await;
    let ctx = &site.ctx;
    site.published("Before").await;
    subtype_rename::rename_subtype(
        ctx,
        &Actor::testing_operator(),
        &name("content"),
        &name("report"),
        name("dispatch"),
    )
    .await
    .expect("renamed");
    let set = ctx
        .stages
        .for_subtype(&name("content"), &name("dispatch"))
        .await
        .expect("sets");
    assert!(set.is_some(), "the renamed type is still in its set");
    // The writer (no publishing move) cannot publish a new item of the renamed type.
    let writer = site.as_user(&site.writer).await;
    let created = ctx
        .entity_access
        .create(
            &writer,
            name("content"),
            name("dispatch"),
            edit("Published at once?", true, json!({ "body": "x" })),
        )
        .await;
    assert!(created.is_err(), "{created:?}");
}

/// G1, failing closed: an item with a pending version is never saved as unstaged, whatever
/// gap in naming takes its type out of every set.
#[corlith_db::test]
async fn g1_an_item_with_a_pending_version_is_never_saved_as_unstaged(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone(), "report").await;
    let ctx = &site.ctx;
    let live = site.published("Live").await;
    let writer = site.as_user(&site.writer).await;
    ctx.entity_access
        .update(
            &writer,
            live.id,
            live.revision_id,
            edit("Embargoed", false, json!({ "body": "secret" })),
        )
        .await
        .expect("pending");
    assert!(site.row(live.id).await.pending.is_some());
    // A naming gap, written past every check: no set covers the type any more.
    let mut set = editorial("report");
    set.subtypes.clear();
    ctx.config
        .set(
            "stage_set.editorial",
            &serde_json::to_value(&set).expect("json"),
        )
        .await
        .expect("written");
    ctx.cache.invalidate_all().await.expect("invalidated");
    assert!(
        ctx.stages
            .for_subtype(&name("content"), &name("report"))
            .await
            .expect("sets")
            .is_none()
    );
    // The item's pending version is the latest; a save of it, published, is refused.
    let row = site.row(live.id).await;
    let refused = ctx
        .entity_access
        .update(
            &writer,
            live.id,
            row.latest_revision_id(),
            edit("Embargoed", true, json!({ "body": "secret" })),
        )
        .await;
    assert!(refused.is_err(), "{refused:?}");
    let refused = ctx
        .entity_access
        .update(
            &writer,
            live.id,
            row.revision_id,
            edit("Embargoed", true, json!({ "body": "secret" })),
        )
        .await;
    assert!(refused.is_err(), "{refused:?}");
    let row = site.row(live.id).await;
    assert_eq!(row.title, "Live");
    assert!(row.pending.is_some());
}

/// G1, the invariant: after a rename, no configuration document names the old subtype (each
/// registered schema says what its documents name; a new one cannot forget).
#[corlith_db::test]
async fn g1_a_rename_leaves_no_configuration_naming_the_old_subtype(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone(), "dispatch_old").await;
    let ctx = &site.ctx;
    let documents = [
        (
            "listing.news",
            json!({ "name": "news", "label": "News", "entity_type": "content",
                    "subtypes": ["dispatch_old"] }),
        ),
        (
            "search.settings",
            json!({ "fields": { "content.dispatch_old": ["body"] },
                    "excluded": ["content.dispatch_old"], "page_size": 10 }),
        ),
        (
            "theme.placements",
            json!({ "placements": [{ "id": "a", "zone": "footer",
                    "piece": { "kind": "text", "text": "Hi" },
                    "conditions": { "subtypes": ["dispatch_old"] } }] }),
        ),
        (
            "paths.pattern.content.dispatch_old",
            json!({ "entity_type": "content", "subtype": "dispatch_old",
                    "alias": "news/[title]" }),
        ),
        (
            "system.site",
            json!({ "name": "Site", "front_page_subtype": "dispatch_old" }),
        ),
        (
            "presentation.content.dispatch_old.card",
            json!({ "entity_type": "content", "subtype": "dispatch_old", "name": "card",
                    "label": "Card", "sections": [{ "name": "main", "label": "Main" }] }),
        ),
        // Configuration translation: the overlays of the subtype's own document, of a document
        // named after the subtype and of one that only lists it.
        (
            "config_translation.fr.subtype.content.dispatch_old",
            json!({ "texts": { "label": "Dépêche" } }),
        ),
        (
            "config_translation.fr.presentation.content.dispatch_old.card",
            json!({ "texts": { "label": "Carte", "sections.main.label": "Principal" } }),
        ),
        (
            "config_translation.fr.listing.news",
            json!({ "texts": { "label": "Actualités" } }),
        ),
    ];
    for (document, data) in &documents {
        ctx.config.set(document, data).await.expect("written");
    }
    subtype_rename::rename_subtype(
        ctx,
        &Actor::testing_operator(),
        &name("content"),
        &name("dispatch_old"),
        name("dispatch_new"),
    )
    .await
    .expect("renamed");
    fn names_it(value: &Value) -> bool {
        match value {
            Value::String(text) => text == "dispatch_old" || text.ends_with(".dispatch_old"),
            Value::Array(items) => items.iter().any(names_it),
            Value::Object(map) => map
                .iter()
                .any(|(key, value)| key.contains("dispatch_old") || names_it(value)),
            _ => false,
        }
    }
    let stale: Vec<String> = ctx
        .config
        .list("")
        .await
        .expect("documents")
        .into_iter()
        .filter(|(document, data)| document.contains("dispatch_old") || names_it(data))
        .map(|(document, _)| document)
        .collect();
    assert!(stale.is_empty(), "still naming the old subtype: {stale:?}");
    for document in [
        "listing.news",
        "search.settings",
        "theme.placements",
        "paths.pattern.content.dispatch_new",
        "system.site",
        "stage_set.editorial",
    ] {
        let data = ctx.config.get(document).await.expect("read");
        assert!(
            data.is_some_and(|data| data.to_string().contains("dispatch_new")),
            "{document} names the new subtype"
        );
    }
    // The overlays moved with their documents, their texts intact.
    for (document, texts) in [
        (
            "config_translation.fr.subtype.content.dispatch_new",
            json!({ "label": "Dépêche" }),
        ),
        (
            "config_translation.fr.presentation.content.dispatch_new.card",
            json!({ "label": "Carte", "sections.main.label": "Principal" }),
        ),
        (
            "config_translation.fr.listing.news",
            json!({ "label": "Actualités" }),
        ),
    ] {
        let data = ctx.config.get(document).await.expect("read");
        assert_eq!(
            data,
            Some(json!({ "texts": texts })),
            "{document} moved with its original"
        );
    }
}

// -- G3 -------------------------------------------------------------------------------------

/// G3: a file named only by a pending version stayed temporary — collected after the grace
/// period, and refused to the reviewer's move as "someone else's" file.
#[corlith_db::test]
async fn g3_a_reviewer_promotes_a_pending_version_with_the_authors_upload(db: Db) {
    let clock = corlith_cache::ManualClock::fixed();
    let app = app_on(db, clock.clone()).await;
    let site = Site::new(app.context().clone(), "report").await;
    let ctx = &site.ctx;
    let live = site.published("Live").await;
    let writer = site.as_user(&site.writer).await;
    let file = upload(ctx, &writer).await;
    ctx.entity_access
        .update(
            &writer,
            live.id,
            live.revision_id,
            edit(
                "With a cover",
                false,
                json!({ "body": "new", "cover": { "file_id": file.id, "alt": "Grey" } }),
            ),
        )
        .await
        .expect("pending");
    // Collection past the grace period leaves the file the pending version names.
    clock.advance(std::time::Duration::from_secs(7 * 3600));
    corlith_kernel::file_uses::collect(ctx)
        .await
        .expect("collected");
    assert!(
        !ctx.media
            .files()
            .find(&[file.id])
            .await
            .expect("found")
            .is_empty(),
        "the pending version's file survives collection"
    );
    site.move_item(&site.writer, &live, "submit")
        .await
        .expect("submitted");
    let published = site
        .move_item(&site.publisher, &live, "publish")
        .await
        .expect("the reviewer publishes the author's upload");
    assert_eq!(published.fields["cover"]["file_id"], json!(file.id));
}

// -- G5 -------------------------------------------------------------------------------------

/// G5: a plugin's host write changed a published staged item's title at once, with no review.
#[corlith_db::test]
async fn g5_a_plugin_write_of_a_published_staged_item_never_changes_it_at_once(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone(), "report").await;
    let ctx = &site.ctx;
    let live = site.published("Live").await;
    let host = KernelHost::new(ctx.entities.clone(), ctx.config.clone(), ctx.kv.clone());
    let written = host
        .entity_save(
            &name("helper"),
            &name("content"),
            json!({ "id": live.id, "title": "Changed by a plugin" }),
        )
        .await;
    let row = site.row(live.id).await;
    assert_eq!(row.title, "Live", "{written:?}");
    // Nor any raw save of its title or fields.
    let raw = ctx
        .entities
        .update(
            row.id,
            row.revision_id,
            EntityData {
                title: "Raw".into(),
                ..row.data()
            },
            corlith_entity::RevisionMeta::default(),
        )
        .await;
    assert!(raw.is_err(), "{raw:?}");
    assert_eq!(site.row(live.id).await.title, "Live");
}

/// G5: a promotion replaced the row with the pending version even when the row's content had
/// changed since the version was saved: that change was silently undone.
#[corlith_db::test]
async fn g5_a_promotion_never_silently_undoes_a_change_to_the_row(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone(), "report").await;
    let ctx = &site.ctx;
    let live = site.published("Live").await;
    let writer = site.as_user(&site.writer).await;
    ctx.entity_access
        .update(
            &writer,
            live.id,
            live.revision_id,
            edit("Pending", false, json!({ "body": "pending" })),
        )
        .await
        .expect("pending");
    site.move_item(&site.writer, &live, "submit")
        .await
        .expect("submitted");
    // The row's content changes after the pending version was saved (written as a writer that
    // records no revision would: only the row).
    app.context()
        .db
        .execute(
            &Query::update()
                .table("entities")
                .value("title", "Changed meanwhile")
                .and_where(Expr::col("id").eq(live.id))
                .to_owned(),
        )
        .await
        .expect("changed");
    let refused = site.move_item(&site.publisher, &live, "publish").await;
    assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
    assert_eq!(site.row(live.id).await.title, "Changed meanwhile");
}

// -- G14 ------------------------------------------------------------------------------------

/// G14: changing a move so that it publishes (or drops the own-work rule) kept every grant of
/// it, so its holders silently became publishers; and moves into live stages were not
/// restricted.
#[corlith_db::test]
async fn g14_changing_a_moves_target_to_live_retires_its_grants(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone(), "report").await;
    let ctx = &site.ctx;
    let mut set = editorial("report");
    for mv in &mut set.moves {
        if mv.name.as_str() == "submit" {
            mv.to = name("published");
        }
    }
    stages::config::save(ctx, &Actor::testing_operator(), set, false)
        .await
        .expect("saved");
    let grants = ctx.roles.permissions_of("writer").await.expect("grants");
    assert!(
        !grants.iter().any(|g| g == "stage_move.editorial.submit"),
        "{grants:?}"
    );
    // Clearing the own-work rule retires the move's grants too.
    let mut set = editorial("report");
    set.moves.retain(|mv| mv.name.as_str() != "submit");
    let before = ctx.roles.permissions_of("publisher").await.expect("grants");
    assert!(before.iter().any(|g| g == "stage_move.editorial.publish"));
    for mv in &mut set.moves {
        mv.not_by_author = false;
    }
    stages::config::save(ctx, &Actor::testing_operator(), set, false)
        .await
        .expect("saved");
    let grants = ctx.roles.permissions_of("publisher").await.expect("grants");
    assert!(
        !grants.iter().any(|g| g == "stage_move.editorial.publish"),
        "{grants:?}"
    );
    // A move into a live stage is publishing authority: restricted.
    let publish = ctx
        .permissions
        .get("stage_move.editorial.publish")
        .expect("declared");
    assert!(publish.restricted);
}

/// The plugin host as the application wires it: with the review stages.
fn plugin_host(ctx: &AppContext) -> std::sync::Arc<KernelHost> {
    KernelHost::with_access(
        ctx.entities.clone(),
        ctx.config.clone(),
        ctx.kv.clone(),
        Some(ctx.entity_access.clone()),
    )
}

/// G5 (host routing): with the review stages wired, a plugin's write of a published staged
/// item becomes a pending version in the starting stage.
#[corlith_db::test]
async fn g5_a_plugin_write_of_a_published_staged_item_waits_for_review(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone(), "report").await;
    let ctx = &site.ctx;
    let live = site.published("Live").await;
    let host = plugin_host(ctx);
    let written = host
        .entity_save(
            &name("helper"),
            &name("content"),
            json!({ "id": live.id, "title": "Changed by a plugin" }),
        )
        .await
        .expect("held for review");
    let row = site.row(live.id).await;
    assert_eq!(row.title, "Live");
    let pending = row.pending.as_ref().expect("a pending version");
    assert_eq!(pending.stage, "draft");
    assert_eq!(written["title"], json!("Changed by a plugin"));
}

// -- G9, G10, G11 (two-step) ------------------------------------------------------------------

/// A role `reviewers` (one permission) that requires two-step sign-in, held by an administrator;
/// returns the administrator.
async fn marked_role_an_administrator_holds(ctx: &AppContext) -> User {
    role(ctx, "reviewers", &["content.view_unpublished"]).await;
    governance::update_role_with(
        ctx,
        &Actor::testing_operator(),
        "reviewers",
        corlith_auth::RoleUpdate::default(),
        Some(true),
    )
    .await
    .expect("marked");
    user(ctx, "ada", &["administrator", "reviewers"]).await
}

/// G9: a limited role administrator deleted a marked role an administrator holds, which
/// removed its two-step mark: the unmark F11 reserves to full authority.
#[corlith_db::test]
async fn g9_attack_a_limited_actor_cannot_delete_a_marked_role_administrators_hold(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let admin = marked_role_an_administrator_holds(ctx).await;
    role(
        ctx,
        "role_admins",
        &[
            "admin.access",
            "role.administer",
            "content.view_unpublished",
        ],
    )
    .await;
    let limited = user(ctx, "rolf", &["role_admins"]).await;
    let refused = governance::delete_role(
        ctx,
        &Actor::unattended(limited.id),
        "reviewers",
        &["admin.access"],
    )
    .await;
    assert!(
        matches!(refused, Err(Error::AccessDenied(_))),
        "{refused:?}"
    );
    assert!(ctx.users.two_step_required(admin.id).await.expect("read"));
}

/// G10: a limited user administrator changed the address of an account that must still set up
/// two-step sign-in, so the enrolment code went to the administrator's mailbox.
#[corlith_db::test]
async fn g10_attack_a_user_administrator_cannot_mail_itself_an_enrolment_code(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "staff", &["content.view_published"]).await;
    governance::update_role_with(
        ctx,
        &Actor::testing_operator(),
        "staff",
        corlith_auth::RoleUpdate::default(),
        Some(true),
    )
    .await
    .expect("marked");
    let target = user(ctx, "tina", &["staff"]).await;
    role(
        ctx,
        "people",
        &["admin.access", "user.administer", "content.view_published"],
    )
    .await;
    let limited = user(ctx, "uli", &["people"]).await;
    let change = |email: &str| governance::UserChange {
        username: "tina".into(),
        email: email.into(),
        status: corlith_auth::UserStatus::Active,
        roles: vec!["staff".into()],
        password: None,
    };
    let refused = governance::update_user(
        ctx,
        &Actor::unattended(limited.id),
        target.id,
        change("attacker@example.com"),
        &[],
    )
    .await;
    assert!(matches!(refused, Err(Error::Validation(_))), "{refused:?}");
    assert_eq!(
        ctx.users.get(target.id).await.expect("read").email,
        "tina@example.com"
    );
    // A change of address voids the enrolment codes issued for the old one.
    governance::two_step::issue_enrolment_code(
        ctx,
        &Actor::testing_operator(),
        target.id,
        None,
        None,
    )
    .await
    .expect("issued");
    governance::update_user(
        ctx,
        &Actor::testing_operator(),
        target.id,
        change("tina.new@example.com"),
        &[],
    )
    .await
    .expect("changed by the operator");
    assert!(
        ctx.users
            .enrolment_code_source(target.id)
            .await
            .expect("read")
            .is_none()
    );
}

/// G11: confirming a new authenticator was not throttled: a copied session with the password
/// could guess the six-digit code for the setup's whole lifetime.
#[corlith_db::test]
async fn g11_attack_a_copied_session_cannot_guess_the_new_authenticators_code(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let owner = user(ctx, "una", &[]).await;
    let actor = Actor::unattended(owner.id);
    let setup = governance::two_step::start(ctx, &actor, PASSWORD, None)
        .await
        .expect("started");
    let now = corlith_auth::time_step(chrono::Utc::now());
    let right = format!("{:06}", setup.secret.code_at(now));
    let taken: Vec<String> = (-1..=1)
        .map(|offset| format!("{:06}", setup.secret.code_at(now + offset)))
        .collect();
    let wrong: Vec<String> = (0..20)
        .map(|n| format!("{:06}", 100_000 + n * 7919))
        .filter(|code| !taken.contains(code))
        .take(5)
        .collect();
    for code in &wrong {
        let refused =
            governance::two_step::confirm(ctx, &actor, PASSWORD, &setup.binding, code).await;
        assert!(refused.is_err());
    }
    let late = governance::two_step::confirm(ctx, &actor, PASSWORD, &setup.binding, &right).await;
    assert!(
        late.is_err(),
        "the right code after five wrong ones: {late:?}"
    );
    assert!(
        !ctx.users
            .two_step_status(owner.id)
            .await
            .expect("status")
            .enrolled()
    );
}

// -- G6 -------------------------------------------------------------------------------------

/// G6: the prune kept the newest records overall, so what anonymous requests made one source
/// say evicted every earlier record of every other source.
#[corlith_db::test]
async fn g6_prune_keeps_security_events_under_anonymous_volume(db: Db) {
    use corlith_kernel::events::{Event, EventQuery};
    let app = app(db).await;
    let ctx = app.context();
    ctx.events
        .record(Event::error(
            "plugin",
            "plugin.suspended",
            "the plugin `helper` was suspended",
        ))
        .await;
    for index in 0..150 {
        ctx.events
            .record(Event::warning(
                "http",
                format!("csrf.failed{index}"),
                "CSRF check failed",
            ))
            .await;
    }
    ctx.events
        .prune(std::time::Duration::from_secs(24 * 3600), 100)
        .await
        .expect("pruned");
    let kept = ctx
        .events
        .list(&EventQuery {
            source: Some("plugin".into()),
            limit: 10,
            ..EventQuery::default()
        })
        .await
        .expect("read");
    assert_eq!(
        kept.items.len(),
        1,
        "the plugin's record survives the flood"
    );
}

// -- G18 ------------------------------------------------------------------------------------

/// `len` random characters of `alphabet`.
fn random_of(alphabet: &str, len: usize) -> String {
    let symbols: Vec<char> = alphabet.chars().collect();
    (0..len)
        .map(|_| symbols[usize::from(rand::random::<u16>()) % symbols.len()])
        .collect()
}

const BASE64URL: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
const CODE_SYMBOLS: &str = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// One generated secret of every shape Corlith makes, each with how it could appear in a log
/// line.
fn generated_secrets() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let (_, token, _) = corlith_api::token::generate();
    let token = token.expose().to_owned();
    out.push((token.clone(), format!("Authorization: Bearer {token}")));
    out.push((token.clone(), format!("refused the token {token}")));
    let session = random_of(BASE64URL, 22);
    out.push((session.clone(), format!("session {session} expired")));
    out.push((session.clone(), format!(r#"{{"session":"{session}"}}"#)));
    let csrf = random_of(BASE64URL, 43);
    out.push((csrf.clone(), format!("CSRF check failed for {csrf}")));
    out.push((csrf.clone(), format!("x-xsrf-token: {csrf}")));
    let code = random_of(CODE_SYMBOLS, 16);
    let grouped = code
        .as_bytes()
        .chunks(4)
        .map(|group| String::from_utf8_lossy(group).into_owned())
        .collect::<Vec<_>>()
        .join("-");
    out.push((grouped.clone(), format!("recovery code {grouped} used")));
    out.push((code.clone(), format!("enrolment code {code} mailed")));
    out.push((
        code.to_ascii_lowercase(),
        format!("typed {}", code.to_ascii_lowercase()),
    ));
    let totp = format!("{:06}", rand::random::<u32>() % 1_000_000);
    out.push((totp.clone(), format!("the code {totp} was not valid")));
    out.push((totp.clone(), format!("otp={totp}")));
    let cursor = random_of(BASE64URL, 96);
    out.push((cursor.clone(), format!("GET /news?after={cursor}")));
    let signature = random_of(BASE64URL, 43);
    let file = uuid::Uuid::now_v7();
    out.push((
        signature.clone(),
        format!("GET /files/renditions/thumb/{file}?exp=1797360000&sig={signature}"),
    ));
    let password = random_of(BASE64URL, 12);
    out.push((password.clone(), format!(r#"{{"password":"{password}"}}"#)));
    out.push((password.clone(), format!("password = {password}")));
    out
}

/// G18: redaction was shape-based with gaps; no generated secret of any shape Corlith makes
/// survives a record, made directly or captured from the logs.
#[corlith_db::test]
async fn g18_no_generated_secret_survives_a_record(db: Db) {
    use corlith_kernel::events::{CaptureLayer, Event, EventQuery, drain_captured};
    use tracing_subscriber::layer::SubscriberExt;
    let app = app(db).await;
    let ctx = app.context();
    let mut secrets = Vec::new();
    for round in 0..20 {
        for (index, (secret, line)) in generated_secrets().into_iter().enumerate() {
            ctx.events
                .record(
                    Event::warning("secrets", format!("direct{round}x{index}"), line.clone())
                        .with("context", line.clone()),
                )
                .await;
            let subscriber = tracing_subscriber::registry().with(CaptureLayer);
            tracing::subscriber::with_default(subscriber, || {
                tracing::warn!(target: "corlith_secrets::probe", error = %line, "{line}");
            });
            secrets.push(secret);
        }
        drain_captured(&ctx.events).await;
    }
    let stored = ctx
        .events
        .list(&EventQuery {
            limit: 10_000,
            ..EventQuery::default()
        })
        .await
        .expect("read");
    assert!(stored.items.len() > 100, "{}", stored.items.len());
    for event in &stored.items {
        let text = format!("{} {:?}", event.message, event.detail);
        for secret in &secrets {
            assert!(!text.contains(secret.as_str()), "{secret} survived: {text}");
        }
    }
}

/// G18 with interface translation: a message is shown in the viewer's language, so a secret
/// that reaches a record inside a message's French wording (an error's text, rendered for the
/// request) is redacted exactly as in English.
#[corlith_db::test]
async fn g18_no_generated_secret_survives_a_record_in_another_language(db: Db) {
    use corlith_core::{Text, msg};
    use corlith_kernel::events::{CaptureLayer, Event, EventQuery, drain_captured};
    use tracing_subscriber::layer::SubscriberExt;
    let app = app(db).await;
    let ctx = app.context();
    let french = corlith_i18n::messages("fr", false, &corlith_i18n::Additions::default());
    let mut secrets = Vec::new();
    for round in 0..10 {
        for (index, (secret, line)) in generated_secrets().into_iter().enumerate() {
            for (kind, message) in [
                ("status", msg!("auth-status-invalid", value = line.as_str())),
                ("changed", msg!("kernel-stages-changed", id = line.as_str())),
                (
                    "pending",
                    msg!(
                        "entity-referenced-by-pending",
                        target = line.as_str(),
                        source = "x",
                        field = "body"
                    ),
                ),
            ] {
                let shown = Text::from(message).localized(&french);
                assert!(shown.contains(&line), "{kind}: the line is in {shown}");
                assert_ne!(
                    shown,
                    Text::from(msg!("auth-status-invalid", value = line.as_str())).as_str(),
                    "{kind}: shown in French"
                );
                ctx.events
                    .record(
                        Event::warning(
                            "secrets",
                            format!("fr{round}x{index}{kind}"),
                            shown.clone(),
                        )
                        .with("context", shown.clone()),
                    )
                    .await;
                let subscriber = tracing_subscriber::registry().with(CaptureLayer);
                tracing::subscriber::with_default(subscriber, || {
                    tracing::warn!(target: "corlith_secrets::probe", error = %shown, "{shown}");
                });
            }
            secrets.push(secret);
        }
        drain_captured(&ctx.events).await;
    }
    let stored = ctx
        .events
        .list(&EventQuery {
            limit: 10_000,
            ..EventQuery::default()
        })
        .await
        .expect("read");
    assert!(stored.items.len() > 100, "{}", stored.items.len());
    for event in &stored.items {
        let text = format!("{} {:?}", event.message, event.detail);
        for secret in &secrets {
            assert!(!text.contains(secret.as_str()), "{secret} survived: {text}");
        }
    }
}

// ---------------------------------------------------------------------------------------
// G17: a full-text query the database cannot read

/// The index of the database, with `clause` added to what it asks for.
#[derive(Debug)]
struct Asking {
    native: NativeIndex,
    clause: &'static str,
}

#[async_trait::async_trait]
impl SearchIndex for Asking {
    fn name(&self) -> &'static str {
        "asking"
    }

    async fn store(&self, db: &Db, document: &Document) -> corlith_core::Result<()> {
        self.native.store(db, document).await
    }

    async fn remove(&self, db: &Db, ids: &[uuid::Uuid]) -> corlith_core::Result<()> {
        self.native.remove(db, ids).await
    }

    async fn candidates(
        &self,
        _: &Db,
        terms: &Terms,
        scope: &Scope<'_>,
    ) -> corlith_core::Result<Candidates> {
        let mut statement = self.native.statement(terms, scope)?;
        let text = match (self.clause, self.native.backend) {
            ("unreadable words", Backend::Postgres) => frag(
                Dialect::Postgres,
                "to_tsvector('simple'::regconfig, title_terms) @@ \
                     to_tsquery('simple'::regconfig, ?)",
                ["&"],
            )?,
            ("unreadable words", Backend::MySql | Backend::MariaDb) => frag(
                Dialect::MySql,
                "MATCH (title_terms) AGAINST (? IN BOOLEAN MODE)",
                ["+*"],
            )?,
            ("unreadable words", Backend::Sqlite) => frag(
                Dialect::Sqlite,
                "seq IN (SELECT rowid FROM search_fts WHERE search_fts MATCH ?)",
                ["\""],
            )?,
            // Something else that is wrong: it stays an error. Not a quoted name, which SQLite
            // would read as a word.
            (_, backend) => frag(
                match backend {
                    Backend::Postgres => Dialect::Postgres,
                    Backend::MySql | Backend::MariaDb => Dialect::MySql,
                    Backend::Sqlite => Dialect::Sqlite,
                },
                "a_column_that_is_not_there = ?",
                ["1"],
            )?,
        };
        statement.and_where(text);
        Ok(Candidates::Rows(Box::new(statement)))
    }
}

async fn searched(db: Db, clause: &'static str) -> corlith_core::Result<u64> {
    let native = NativeIndex {
        backend: db.backend(),
    };
    let app = AppBuilder::testing(db)
        .search_index(std::sync::Arc::new(Asking { native, clause }))
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    // Something is in the index: over an empty one SQLite never reads the words.
    let site = Site::new(ctx.clone(), "report").await;
    site.published("Anything").await;
    corlith_jobs::testing::InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("indexed");
    let root = user(ctx, "root", &["administrator"]).await;
    let principal = ctx
        .access
        .principal_for(Some(root.id))
        .await
        .expect("principal");
    let request = search::Request {
        text: "anything",
        page: 0,
        page_size: None,
        languages: search::Languages::Every,
        entity_type: None,
        subtype: None,
        status: None,
        restriction: None,
    };
    search::run(ctx, &principal, &request)
        .await
        .map(|found| found.total)
}

/// G17: words the database cannot read find nothing; they were a 500.
#[corlith_db::test]
async fn g17_a_query_the_database_cannot_read_finds_nothing(db: Db) {
    assert_eq!(searched(db, "unreadable words").await.expect("searches"), 0);
}

/// Only that is forgiven: any other error of the database stays one.
#[corlith_db::test]
async fn g17_another_error_of_the_database_stays_an_error(db: Db) {
    let found = searched(db, "a missing column").await;
    assert!(matches!(found, Err(Error::Storage(_))), "{found:?}");
}
