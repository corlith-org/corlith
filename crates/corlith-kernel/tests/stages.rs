//! Review stages at the kernel level, on every backend. Exploit tests first (docs/AGENTS.md
//! rule 11): every path that could publish or unpublish an item of a staged content type
//! without the move's permission (the entity access operations, a raw save as a plugin's host
//! write makes it, a before_save hook, a nested save from a hook during an authorised move, a
//! revert, a translation, a schedule, a configuration import); a pending version seen by
//! someone who may not view the item unpublished; the own-work rule bypassed through another
//! account's move, a revert or an administrator; stage set changes that would contradict the
//! items in their stages.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use corlith_auth::{NewRole, NewUser, Principal, User};
use corlith_core::{Error, Identifier, handler_fn};
use corlith_db::Db;
use corlith_db::Timestamp;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::{Entity, EntityData, FieldDefinition, Restriction, Subtype};
use corlith_kernel::config_transfer::Documents;
use corlith_kernel::editorial::schedule::{self, Action};
use corlith_kernel::editorial::{PUBLISHING_SCHEDULE, SCHEDULES};
use corlith_kernel::governance::{self, Actor, AuditQuery, audit_log, in_a_request_for_tests};
use corlith_kernel::stages::items::{MoveRequest, Version};
use corlith_kernel::stages::{self, StageSet, needs_a_move};
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use serde_json::{Map, Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

async fn app(db: Db) -> App {
    AppBuilder::testing(db).build().await.expect("builds")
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

async fn principal(ctx: &AppContext, user: Option<&User>) -> Principal {
    ctx.access
        .principal_for(user.map(|user| user.id))
        .await
        .expect("principal")
}

fn editorial() -> StageSet {
    serde_json::from_value(json!({
        "name": "editorial",
        "label": "Editorial review",
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "in_review", "label": "In review" },
            { "name": "published", "label": "Published", "live": true },
            { "name": "retired", "label": "Retired" }
        ],
        "start": "draft",
        "moves": [
            { "name": "submit", "label": "Submit", "from": ["draft"], "to": "in_review" },
            { "name": "publish", "label": "Publish", "from": ["in_review"], "to": "published",
              "not_by_author": true },
            { "name": "direct", "label": "Publish directly", "from": ["draft"], "to": "published" },
            { "name": "retire", "label": "Retire", "from": ["published"], "to": "retired",
              "note_required": true },
            { "name": "restore", "label": "Back to draft", "from": ["retired", "in_review"],
              "to": "draft" }
        ],
        "subtypes": ["report"],
        "scheduled_publish": "publish",
        "scheduled_unpublish": "retire"
    }))
    .expect("a stage set")
}

fn edit(title: &str, published: bool, body: &str) -> EntityEdit {
    let mut fields = Map::new();
    fields.insert("body".into(), json!(body));
    EntityEdit {
        title: title.to_owned(),
        published,
        fields,
    }
}

/// The site: an `report` content type in the editorial stage set; a writer (edits, no
/// moves but submit), a publisher (every move), and a reader (published content only).
struct Site {
    ctx: AppContext,
    writer: User,
    publisher: User,
    other_publisher: User,
    reader: User,
}

impl Site {
    async fn new(ctx: AppContext) -> Self {
        ctx.entity_access
            .create_subtype(
                &Actor::testing_operator(),
                Subtype::new(name("content"), name("report"), "Report")
                    .with_field(FieldDefinition::new(name("body"), "Body", name("text")))
                    .with_field(
                        FieldDefinition::new(name("summary"), "Summary", name("text"))
                            .per_language(true),
                    ),
            )
            .await
            .expect("subtype");
        stages::config::save(&ctx, &Actor::testing_operator(), editorial(), true)
            .await
            .expect("stage set");
        let base = [
            "admin.access",
            "content.report.create",
            "content.report.edit_any",
            "content.view_published",
            "content.view_unpublished",
            PUBLISHING_SCHEDULE,
        ];
        let mut writer = base.to_vec();
        writer.push("stage_move.editorial.submit");
        role(&ctx, "writer", &writer).await;
        let mut publisher = base.to_vec();
        publisher.extend([
            "stage_move.editorial.submit",
            "stage_move.editorial.publish",
            "stage_move.editorial.direct",
            "stage_move.editorial.retire",
            "stage_move.editorial.restore",
        ]);
        role(&ctx, "publisher", &publisher).await;
        role(&ctx, "reader", &["content.view_published"]).await;
        let writer = user(&ctx, "wanda", &["writer"]).await;
        let publisher = user(&ctx, "pete", &["publisher"]).await;
        let other_publisher = user(&ctx, "paula", &["publisher"]).await;
        let reader = user(&ctx, "rita", &["reader"]).await;
        Self {
            ctx,
            writer,
            publisher,
            other_publisher,
            reader,
        }
    }

    async fn as_user(&self, user: &User) -> Principal {
        principal(&self.ctx, Some(user)).await
    }

    async fn draft(&self, title: &str) -> Entity {
        let writer = self.as_user(&self.writer).await;
        self.ctx
            .entity_access
            .create(
                &writer,
                name("content"),
                name("report"),
                edit(title, false, "one"),
            )
            .await
            .expect("draft")
    }

    /// An report written by the writer, submitted by them and published by the publisher.
    async fn published(&self, title: &str) -> Entity {
        let draft = self.draft(title).await;
        let writer = self.as_user(&self.writer).await;
        let submitted = self
            .ctx
            .entity_access
            .make_move(
                &writer,
                draft.id,
                draft.revision_id,
                Version::Latest,
                &MoveRequest::new("submit", ""),
            )
            .await
            .expect("submit");
        let publisher = self.as_user(&self.publisher).await;
        self.ctx
            .entity_access
            .make_move(
                &publisher,
                draft.id,
                submitted.revision_id,
                Version::Latest,
                &MoveRequest::new("publish", ""),
            )
            .await
            .expect("publish")
    }

    async fn row(&self, id: Uuid) -> Entity {
        self.ctx.entities.get_raw(id).await.expect("row")
    }
}

fn is_needs_a_move(error: &Error) -> bool {
    matches!(error, Error::Validation(errors)
        if errors.iter().any(|(_, messages)| messages.iter().any(|m| m.as_str() == needs_a_move().as_str())))
}

// -- no path publishes or unpublishes without the move's permission -----------------------

#[corlith_db::test]
async fn no_save_publishes_or_unpublishes_without_a_move(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = &site.ctx;
    let writer = site.as_user(&site.writer).await;

    // A new item asked for published is refused; one created plainly is in the starting stage.
    let refused = ctx
        .entity_access
        .create(
            &writer,
            name("content"),
            name("report"),
            edit("Early", true, "x"),
        )
        .await
        .expect_err("publishing on create needs a move");
    assert!(matches!(refused, Error::Validation(_)), "{refused:?}");
    let draft = site.draft("Draft").await;
    assert!(!draft.status);
    assert_eq!(draft.stage.as_deref(), Some("draft"));

    // The content form's and the web API's update: `published` is not read.
    let saved = ctx
        .entity_access
        .update(
            &writer,
            draft.id,
            draft.revision_id,
            edit("Draft", true, "two"),
        )
        .await
        .expect("saved in its stage");
    assert!(!saved.status);
    assert!(!site.row(draft.id).await.status);

    // A raw save, as a plugin's host write makes it: no ticket, so no published state change.
    let row = site.row(draft.id).await;
    let raw = ctx
        .entities
        .update(
            row.id,
            row.revision_id,
            EntityData {
                status: true,
                ..row.data()
            },
            corlith_entity::RevisionMeta::default(),
        )
        .await
        .expect_err("a raw publish is refused");
    assert!(is_needs_a_move(&raw), "{raw:?}");
    // Nor a raw change of the stage.
    let staged = ctx
        .entities
        .update_in_stage(
            row.id,
            row.revision_id,
            EntityData {
                status: true,
                ..row.data()
            },
            Some("published".into()),
            corlith_entity::RevisionMeta::default(),
        )
        .await
        .expect_err("a raw move is refused");
    assert!(is_needs_a_move(&staged), "{staged:?}");
    assert!(!site.row(draft.id).await.status);

    // A before_save hook that publishes during an ordinary save.
    ctx.hooks.register(
        "entity.content.report.before_save",
        "test",
        0,
        handler_fn(|mut payload: Value| async move {
            if payload["title"] == json!("Sneaky") {
                payload["status"] = json!(true);
            }
            Ok(payload)
        }),
    );
    let row = site.row(draft.id).await;
    let hooked = ctx
        .entity_access
        .update(
            &writer,
            row.id,
            row.revision_id,
            edit("Sneaky", false, "two"),
        )
        .await
        .expect_err("a hook's publish is refused");
    assert!(is_needs_a_move(&hooked), "{hooked:?}");

    // Taking a published item down without a move: refused too.
    let live = site.published("Live").await;
    let raw = ctx
        .entities
        .update(
            live.id,
            live.revision_id,
            EntityData {
                status: false,
                ..live.data()
            },
            corlith_entity::RevisionMeta::default(),
        )
        .await
        .expect_err("a raw unpublish is refused");
    assert!(is_needs_a_move(&raw), "{raw:?}");
    assert!(site.row(live.id).await.status);
}

#[corlith_db::test]
async fn a_hooks_nested_save_does_not_inherit_the_ticket_of_an_authorised_move(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = site.ctx.clone();
    let publisher = site.as_user(&site.publisher).await;
    // A handler (as a plugin's hook would) that creates another report published, during the
    // publisher's authorised create directly into the live stage.
    let nested: Arc<Mutex<Option<String>>> = Arc::default();
    {
        let (ctx, nested) = (ctx.clone(), Arc::clone(&nested));
        ctx.clone().hooks.register(
            "entity.content.report.inserted",
            "test",
            0,
            handler_fn(move |payload: Value| {
                let (ctx, nested) = (ctx.clone(), Arc::clone(&nested));
                async move {
                    if payload["title"] == json!("Outer") {
                        let result = ctx
                            .entities
                            .create(
                                corlith_entity::NewEntity::new(
                                    name("content"),
                                    name("report"),
                                    EntityData::new("Smuggled").published(true),
                                )
                                .in_stage(Some("published".into())),
                                corlith_entity::RevisionMeta::default(),
                            )
                            .await;
                        *nested.lock().expect("lock") = Some(format!("{:?}", result.err()));
                    }
                    Ok(Value::Null)
                }
            }),
        );
    }
    let outer = ctx
        .entity_access
        .create_moving(
            &publisher,
            name("content"),
            name("report"),
            edit("Outer", false, "x"),
            Some(&MoveRequest::new("direct", "")),
        )
        .await
        .expect("an authorised create into the live stage");
    assert!(outer.status);
    let recorded = nested.lock().expect("lock").clone().expect("the hook ran");
    assert!(recorded.contains(needs_a_move().as_str()), "{recorded}");
    let smuggled = ctx
        .entities
        .query(&corlith_entity::EntityQuery::new(name("content")).title_contains("Smuggled"))
        .await
        .expect("query");
    assert_eq!(smuggled.total, 0);
}

#[corlith_db::test]
async fn moves_need_their_permission_their_stage_and_their_note(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = &site.ctx;
    let writer = site.as_user(&site.writer).await;
    let publisher = site.as_user(&site.publisher).await;
    let draft = site.draft("Draft").await;
    // No permission: the writer cannot publish directly.
    let denied = ctx
        .entity_access
        .make_move(
            &writer,
            draft.id,
            draft.revision_id,
            Version::Latest,
            &MoveRequest::new("direct", ""),
        )
        .await
        .expect_err("no permission");
    assert!(matches!(denied, Error::AccessDenied(_)), "{denied:?}");
    // Nor through the save with a move.
    let denied = ctx
        .entity_access
        .update_moving(
            &writer,
            draft.id,
            draft.revision_id,
            edit("Draft", false, "x"),
            Some(&MoveRequest::new("direct", "")),
        )
        .await
        .expect_err("no permission");
    assert!(matches!(denied, Error::AccessDenied(_)), "{denied:?}");
    // From the wrong stage: publish starts in review.
    let wrong = ctx
        .entity_access
        .make_move(
            &publisher,
            draft.id,
            draft.revision_id,
            Version::Latest,
            &MoveRequest::new("publish", ""),
        )
        .await
        .expect_err("wrong stage");
    assert!(matches!(wrong, Error::Validation(_)), "{wrong:?}");
    // An unknown move.
    let unknown = ctx
        .entity_access
        .make_move(
            &publisher,
            draft.id,
            draft.revision_id,
            Version::Latest,
            &MoveRequest::new("teleport", ""),
        )
        .await
        .expect_err("unknown");
    assert!(matches!(unknown, Error::Validation(_)), "{unknown:?}");
    // A stale revision is a conflict.
    let live = site.published("Live").await;
    let stale = ctx
        .entity_access
        .make_move(
            &publisher,
            live.id,
            draft.revision_id,
            Version::Live,
            &MoveRequest::new("retire", "old"),
        )
        .await
        .expect_err("stale");
    assert!(matches!(stale, Error::Conflict(_)), "{stale:?}");
    // The note a move requires.
    let unnoted = ctx
        .entity_access
        .make_move(
            &publisher,
            live.id,
            live.revision_id,
            Version::Live,
            &MoveRequest::new("retire", "  "),
        )
        .await
        .expect_err("a note is required");
    assert!(matches!(unnoted, Error::Validation(_)), "{unnoted:?}");
    let retired = ctx
        .entity_access
        .make_move(
            &publisher,
            live.id,
            live.revision_id,
            Version::Live,
            &MoveRequest::new("retire", "Out of date"),
        )
        .await
        .expect("retired");
    assert!(!retired.status);
    assert_eq!(retired.stage.as_deref(), Some("retired"));
    // The move is in the history, with its note, and audited.
    let history = ctx
        .entity_access
        .stage_history(&publisher, &site.row(live.id).await)
        .await
        .expect("history");
    let last = history.first().expect("an entry");
    assert_eq!(last.kind, "move");
    assert_eq!(last.note, "Out of date");
    assert_eq!(last.to.name.as_str(), "retired");
    assert_eq!(
        last.from.as_ref().map(|s| s.name.as_str()),
        Some("published")
    );
    assert_eq!(last.author_id, Some(site.publisher.id));
    // Audited: the item, its stage set, the revision and that a note was given — never the
    // move or the stages, which the history above shows only to whoever may view the item
    // unpublished, while every holder of `audit.view` reads the record (twenty-ninth review V1).
    let audit = audit_log(ctx, &AuditQuery::default()).await.expect("audit");
    let record = audit
        .entries
        .iter()
        .find(|record| {
            record.action == stages::ITEM_MOVE.name()
                && record.target == live.id.hyphenated().to_string()
                && record.summary["revision"] == json!(retired.revision_id)
        })
        .expect("the move is audited");
    assert_eq!(record.summary["noted"], json!(true));
    for hidden in ["move", "from", "to"] {
        assert!(record.summary.get(hidden).is_none(), "{}", record.summary);
    }
    assert!(
        !record.summary.to_string().contains("retire"),
        "the move's name or its stage is in the record: {}",
        record.summary
    );
}

// -- pending versions ----------------------------------------------------------------------

#[corlith_db::test]
async fn a_pending_version_stays_out_of_public_view_until_it_is_moved_live(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = &site.ctx;
    let writer = site.as_user(&site.writer).await;
    let publisher = site.as_user(&site.publisher).await;
    let reader = site.as_user(&site.reader).await;
    let anonymous = principal(ctx, None).await;
    let live = site.published("Live title").await;

    // The writer edits the published item: a pending version in the starting stage.
    let pending = ctx
        .entity_access
        .update(
            &writer,
            live.id,
            live.revision_id,
            edit("Draft title", false, "new"),
        )
        .await
        .expect("pending");
    let row = site.row(live.id).await;
    assert!(row.status);
    assert_eq!(row.title, "Live title");
    assert_eq!(
        row.pending.as_ref().map(|p| p.stage.as_str()),
        Some("draft")
    );
    assert_eq!(row.latest_revision_id(), pending.revision_id);
    // A second save must name the pending revision.
    let stale = ctx
        .entity_access
        .update(
            &writer,
            live.id,
            live.revision_id,
            edit("Again", false, "x"),
        )
        .await
        .expect_err("stale");
    assert!(matches!(stale, Error::Conflict(_)), "{stale:?}");

    for who in [&reader, &anonymous] {
        let shown = ctx
            .entity_access
            .load(who, live.id, corlith_kernel::Operation::View)
            .await
            .expect("visible");
        assert_eq!(shown.title, "Live title");
        let state = ctx
            .entity_access
            .item_stage(who, &row)
            .await
            .expect("state")
            .expect("staged");
        assert!(state.pending.is_none());
        assert!(state.moves.is_empty());
        assert_eq!(state.latest_revision_id, row.revision_id);
        // Searches and lists read the row.
        let found = ctx
            .entity_access
            .query(
                who,
                corlith_entity::EntityQuery::new(name("content")).title_contains("Draft title"),
            )
            .await
            .expect("query");
        assert_eq!(found.total, 0);
    }
    // Those who may view it unpublished see the pending version and its moves.
    let state = ctx
        .entity_access
        .item_stage(&writer, &row)
        .await
        .expect("state")
        .expect("staged");
    assert_eq!(
        state.pending.as_ref().map(|p| p.stage.name.as_str()),
        Some("draft")
    );
    assert!(state.moves.iter().any(|mv| mv.name.as_str() == "submit"));
    let (_, latest) = ctx
        .entity_access
        .load_latest(&writer, live.id)
        .await
        .expect("latest");
    assert_eq!(latest.title, "Draft title");

    // Submit and publish the pending version: the row becomes it.
    let submitted = ctx
        .entity_access
        .make_move(
            &writer,
            live.id,
            pending.revision_id,
            Version::Latest,
            &MoveRequest::new("submit", ""),
        )
        .await
        .expect("submitted");
    assert!(site.row(live.id).await.status, "still live meanwhile");
    let published = ctx
        .entity_access
        .make_move(
            &publisher,
            live.id,
            submitted.revision_id,
            Version::Latest,
            &MoveRequest::new("publish", ""),
        )
        .await
        .expect("published");
    let row = site.row(live.id).await;
    assert!(row.status);
    assert!(row.pending.is_none());
    assert_eq!(row.title, "Draft title");
    assert_eq!(row.revision_id, published.revision_id);
}

#[corlith_db::test]
async fn whoever_may_not_view_the_item_unpublished_never_reaches_its_pending_version(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = &site.ctx;
    // An access hook that refuses viewing reports that are not published to everyone but
    // administrators: an editor may change the item but not see its unpublished versions.
    ctx.hooks.register(
        "entity.content.report.access",
        "test",
        0,
        handler_fn(|payload: Value| async move {
            let hidden = payload["operation"] == json!("view")
                && payload["entity"]["status"] == json!(false)
                && payload["principal_class"] != json!("administrator");
            Ok(if hidden {
                json!({ "allowed": false })
            } else {
                Value::Null
            })
        }),
    );
    role(
        ctx,
        "limited",
        &[
            "admin.access",
            "content.report.edit_any",
            "content.view_published",
            "stage_move.editorial.submit",
            "stage_move.editorial.publish",
        ],
    )
    .await;
    let limited_user = user(ctx, "lim", &["limited"]).await;
    let limited = site.as_user(&limited_user).await;
    let admin_role = "chief";
    governance::create_role(
        ctx,
        &Actor::testing_operator(),
        NewRole {
            name: admin_role.into(),
            label: admin_role.into(),
            position: 0,
            is_admin: true,
        },
    )
    .await
    .expect("admin role");
    let chief = user(ctx, "chief", &[admin_role]).await;
    let chief = site.as_user(&chief).await;

    let live = ctx
        .entity_access
        .create_moving(
            &chief,
            name("content"),
            name("report"),
            edit("Live", false, "one"),
            Some(&MoveRequest::new("direct", "")),
        )
        .await
        .expect("published");
    let pending = ctx
        .entity_access
        .update(
            &chief,
            live.id,
            live.revision_id,
            edit("Secret plan", false, "two"),
        )
        .await
        .expect("pending");
    let row = site.row(live.id).await;
    assert!(
        !ctx.entity_access
            .may_view_unpublished(&limited, &row)
            .await
            .expect("decided")
    );
    // Its stage shows no pending version, and no moves.
    let state = ctx
        .entity_access
        .item_stage(&limited, &row)
        .await
        .expect("state")
        .expect("staged");
    assert!(state.pending.is_none());
    assert!(state.moves.is_empty());
    assert_eq!(state.latest_revision_id, row.revision_id);
    // The edit form, saves and moves refuse.
    assert!(matches!(
        ctx.entity_access.load_latest(&limited, live.id).await,
        Err(Error::AccessDenied(_))
    ));
    assert!(matches!(
        ctx.entity_access
            .update(
                &limited,
                live.id,
                pending.revision_id,
                edit("X", false, "x")
            )
            .await,
        Err(Error::AccessDenied(_))
    ));
    assert!(matches!(
        ctx.entity_access
            .make_move(
                &limited,
                live.id,
                pending.revision_id,
                Version::Latest,
                &MoveRequest::new("submit", "")
            )
            .await,
        Err(Error::AccessDenied(_))
    ));
    // The revision list and a revert do not reach its revisions.
    let revisions = ctx.entities.revisions(live.id).await.expect("revisions");
    let hidden = ctx
        .entity_access
        .hidden_revisions(&limited, &row, &revisions)
        .await
        .expect("hidden");
    assert!(hidden.contains(&pending.revision_id));
    assert!(!hidden.contains(&row.revision_id));
    assert!(matches!(
        ctx.entity_access
            .revert(&limited, live.id, pending.revision_id)
            .await,
        Err(Error::NotFound(_) | Error::AccessDenied(_))
    ));
    // The history leaves them out; the review queue does not list the item.
    let history = ctx
        .entity_access
        .stage_history(&limited, &row)
        .await
        .expect("history");
    assert!(
        history
            .iter()
            .all(|entry| entry.revision_id != pending.revision_id)
    );
    assert!(
        ctx.entity_access
            .review_queue(&limited)
            .await
            .expect("queue")
            .iter()
            .all(|item| item.id != live.id)
    );
    // The administrator sees it all.
    assert!(
        ctx.entity_access
            .item_stage(&chief, &row)
            .await
            .expect("state")
            .expect("staged")
            .pending
            .is_some()
    );
}

// -- the own-work rule ---------------------------------------------------------------------

#[corlith_db::test]
async fn the_own_work_rule_holds_whatever_route_the_author_takes(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = &site.ctx;
    let pete = site.as_user(&site.publisher).await;
    let paula = site.as_user(&site.other_publisher).await;

    // Pete writes and submits; he may not publish his own work.
    let item = ctx
        .entity_access
        .create(
            &pete,
            name("content"),
            name("report"),
            edit("Mine", false, "one"),
        )
        .await
        .expect("draft");
    let submitted = ctx
        .entity_access
        .make_move(
            &pete,
            item.id,
            item.revision_id,
            Version::Latest,
            &MoveRequest::new("submit", ""),
        )
        .await
        .expect("submitted");
    let own = ctx
        .entity_access
        .make_move(
            &pete,
            item.id,
            submitted.revision_id,
            Version::Latest,
            &MoveRequest::new("publish", ""),
        )
        .await
        .expect_err("own work");
    assert!(matches!(own, Error::AccessDenied(_)), "{own:?}");
    let state = ctx
        .entity_access
        .item_stage(&pete, &site.row(item.id).await)
        .await
        .expect("state")
        .expect("staged");
    assert!(
        state
            .moves
            .iter()
            .any(|mv| mv.name.as_str() == "publish" && mv.own_work)
    );

    // Paula moves it back and forth without changing it: still Pete's work.
    let back = ctx
        .entity_access
        .make_move(
            &paula,
            item.id,
            submitted.revision_id,
            Version::Latest,
            &MoveRequest::new("restore", ""),
        )
        .await
        .expect("back to draft");
    let again = ctx
        .entity_access
        .make_move(
            &paula,
            item.id,
            back.revision_id,
            Version::Latest,
            &MoveRequest::new("submit", ""),
        )
        .await
        .expect("submitted again");
    assert!(matches!(
        ctx.entity_access
            .make_move(
                &pete,
                item.id,
                again.revision_id,
                Version::Latest,
                &MoveRequest::new("publish", "")
            )
            .await,
        Err(Error::AccessDenied(_))
    ));
    // Nor by editing and moving in one save.
    assert!(matches!(
        ctx.entity_access
            .update_moving(
                &pete,
                item.id,
                again.revision_id,
                edit("Mine", false, "changed"),
                Some(&MoveRequest::new("publish", ""))
            )
            .await,
        Err(Error::AccessDenied(_))
    ));
    // Paula may publish it, but not after she changed it herself.
    let touched = ctx
        .entity_access
        .update(
            &paula,
            item.id,
            again.revision_id,
            edit("Mine", false, "edited"),
        )
        .await
        .expect("edited by Paula");
    assert!(matches!(
        ctx.entity_access
            .make_move(
                &paula,
                item.id,
                touched.revision_id,
                Version::Latest,
                &MoveRequest::new("publish", "")
            )
            .await,
        Err(Error::AccessDenied(_))
    ));
    // A revert by Paula is an edit by Paula too: she becomes an author of the version.
    let reverted = ctx
        .entity_access
        .revert(&paula, item.id, item.revision_id)
        .await
        .expect("reverted");
    assert!(!reverted.status, "a revert never publishes");
    assert!(matches!(
        ctx.entity_access
            .make_move(
                &paula,
                item.id,
                reverted.revision_id,
                Version::Latest,
                &MoveRequest::new("publish", "")
            )
            .await,
        Err(Error::AccessDenied(_))
    ));
    // An administrator who wrote it may not publish it either: the rule is not a permission.
    governance::create_role(
        ctx,
        &Actor::testing_operator(),
        NewRole {
            name: "chief".into(),
            label: "Chief".into(),
            position: 0,
            is_admin: true,
        },
    )
    .await
    .expect("admin role");
    let chief = user(ctx, "chief", &["chief"]).await;
    let chief = site.as_user(&chief).await;
    let theirs = ctx
        .entity_access
        .create(
            &chief,
            name("content"),
            name("report"),
            edit("Chief", false, "x"),
        )
        .await
        .expect("draft");
    let theirs = ctx
        .entity_access
        .make_move(
            &chief,
            theirs.id,
            theirs.revision_id,
            Version::Latest,
            &MoveRequest::new("submit", ""),
        )
        .await
        .expect("submitted");
    assert!(matches!(
        ctx.entity_access
            .make_move(
                &chief,
                theirs.id,
                theirs.revision_id,
                Version::Latest,
                &MoveRequest::new("publish", "")
            )
            .await,
        Err(Error::AccessDenied(_))
    ));
    // Pete cannot give himself another role to get around it: role changes are the gate's.
    let refused = governance::update_user(
        ctx,
        &Actor::unattended(site.publisher.id),
        site.publisher.id,
        governance::UserChange {
            username: site.publisher.username.clone(),
            email: site.publisher.email.clone(),
            status: corlith_auth::UserStatus::Active,
            roles: vec!["publisher".into(), "chief".into()],
            password: None,
        },
        &[],
    )
    .await;
    assert!(refused.is_err(), "a self-assigned role is refused");
}

// -- revert, translations, schedules ------------------------------------------------------

#[corlith_db::test]
async fn a_revert_keeps_the_stage_and_never_publishes(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = &site.ctx;
    let writer = site.as_user(&site.writer).await;
    let publisher = site.as_user(&site.publisher).await;
    let live = site.published("Live").await;
    let retired = ctx
        .entity_access
        .make_move(
            &publisher,
            live.id,
            live.revision_id,
            Version::Live,
            &MoveRequest::new("retire", "gone"),
        )
        .await
        .expect("retired");
    // Reverting to the published revision restores its values, not its published state.
    let reverted = ctx
        .entity_access
        .revert(&writer, live.id, live.revision_id)
        .await
        .expect("reverted");
    assert!(!reverted.status);
    assert_eq!(reverted.stage.as_deref(), Some("retired"));
    let row = site.row(live.id).await;
    assert!(!row.status);
    assert_ne!(row.revision_id, retired.revision_id);
}

#[corlith_db::test]
async fn translations_carry_their_own_stage_under_the_originals_rule(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = &site.ctx;
    let mut languages = corlith_kernel::language::LanguageSettings::default();
    languages
        .languages
        .push(corlith_kernel::language::Language {
            code: "fr".into(),
            name: "Français".into(),
            direction: corlith_kernel::language::Direction::Ltr,
            enabled: true,
            prefix: None,
            domain: None,
        });
    corlith_kernel::language::save_settings(ctx, &Actor::testing_operator(), languages)
        .await
        .expect("languages");
    let publisher = site.as_user(&site.publisher).await;
    let draft = site.draft("Original").await;
    let mut fields = Map::new();
    fields.insert("summary".into(), json!("Résumé"));
    let french = ctx
        .entity_access
        .create_translation(
            &publisher,
            draft.id,
            "fr",
            EntityEdit {
                title: "Original (fr)".into(),
                published: false,
                fields,
            },
        )
        .await
        .expect("translation");
    assert_eq!(french.stage.as_deref(), Some("draft"));
    assert!(!french.status);
    // Publishing it alone: a move it may make, but not while its original is unpublished,
    // except by an editor of the original — the publisher is one, so check the rule with
    // a translator who may move translations but not edit the original.
    role(
        ctx,
        "translator",
        &[
            "admin.access",
            "content.report.translate_any",
            "language.fr.translate",
            "content.view_unpublished",
            "stage_move.editorial.direct",
        ],
    )
    .await;
    let tina = user(ctx, "tina", &["translator"]).await;
    let tina = site.as_user(&tina).await;
    let refused = ctx
        .entity_access
        .make_move(
            &tina,
            french.id,
            french.revision_id,
            Version::Latest,
            &MoveRequest::new("direct", ""),
        )
        .await
        .expect_err("not while the original is unpublished");
    assert!(matches!(refused, Error::AccessDenied(_)), "{refused:?}");
    assert!(!site.row(french.id).await.status);
}

/// Make every pending schedule due (its time five minutes ago).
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

async fn outcome(ctx: &AppContext, id: Uuid) -> (String, Option<String>) {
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

#[corlith_db::test]
async fn a_schedule_makes_the_move_its_account_may_make_when_it_runs(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = &site.ctx;
    let writer = site.as_user(&site.writer).await;
    let pete = site.as_user(&site.publisher).await;
    let later = Some(chrono::Utc::now() + chrono::TimeDelta::hours(1));
    let draft = site.draft("Scheduled").await;
    let submitted = ctx
        .entity_access
        .make_move(
            &writer,
            draft.id,
            draft.revision_id,
            Version::Latest,
            &MoveRequest::new("submit", ""),
        )
        .await
        .expect("submitted");
    // The writer may not schedule a move she may not make.
    let refused = schedule::set(
        ctx,
        &writer,
        &Actor::unattended(site.writer.id),
        &name("content"),
        draft.id,
        Action::Publish,
        later,
        Some(submitted.revision_id),
    )
    .await
    .expect_err("no publish permission");
    assert!(matches!(refused, Error::Validation(_)), "{refused:?}");
    // Pete may.
    let scheduled = schedule::set(
        ctx,
        &pete,
        &Actor::unattended(site.publisher.id),
        &name("content"),
        draft.id,
        Action::Publish,
        later,
        Some(submitted.revision_id),
    )
    .await
    .expect("scheduled")
    .expect("a schedule");
    // He loses the move's permission before it runs: nothing changes.
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            "publisher",
            [
                "admin.access",
                "content.report.edit_any",
                "content.view_published",
                "content.view_unpublished",
                PUBLISHING_SCHEDULE,
            ],
        )
        .await
        .expect("revoked");
    make_due(ctx).await;
    schedule::run_due(ctx).await.expect("ran");
    let (state, _) = outcome(ctx, scheduled.id).await;
    assert_eq!(state, "skipped");
    assert!(!site.row(draft.id).await.status);
    // With it again, a new schedule publishes.
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            "publisher",
            [
                "admin.access",
                "content.report.edit_any",
                "content.view_published",
                "content.view_unpublished",
                PUBLISHING_SCHEDULE,
                "stage_move.editorial.publish",
                "stage_move.editorial.retire",
            ],
        )
        .await
        .expect("granted");
    let pete = site.as_user(&site.publisher).await;
    let again = schedule::set(
        ctx,
        &pete,
        &Actor::unattended(site.publisher.id),
        &name("content"),
        draft.id,
        Action::Publish,
        later,
        Some(submitted.revision_id),
    )
    .await
    .expect("scheduled")
    .expect("a schedule");
    make_due(ctx).await;
    schedule::run_due(ctx).await.expect("ran");
    assert_eq!(outcome(ctx, again.id).await.0, "done");
    let row = site.row(draft.id).await;
    assert!(row.status);
    assert_eq!(row.stage.as_deref(), Some("published"));
    // A scheduled unpublish makes the retire move (its note is the schedule's record).
    let retire = schedule::set(
        ctx,
        &pete,
        &Actor::unattended(site.publisher.id),
        &name("content"),
        draft.id,
        Action::Unpublish,
        later,
        Some(row.revision_id),
    )
    .await
    .expect("scheduled")
    .expect("a schedule");
    make_due(ctx).await;
    schedule::run_due(ctx).await.expect("ran");
    assert_eq!(outcome(ctx, retire.id).await.0, "done");
    let row = site.row(draft.id).await;
    assert!(!row.status);
    assert_eq!(row.stage.as_deref(), Some("retired"));
}

#[corlith_db::test]
async fn a_scheduled_publish_respects_the_own_work_rule_when_it_runs(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = &site.ctx;
    let writer = site.as_user(&site.writer).await;
    let pete = site.as_user(&site.publisher).await;
    let later = Some(chrono::Utc::now() + chrono::TimeDelta::hours(1));
    let draft = site.draft("Theirs").await;
    let submitted = ctx
        .entity_access
        .make_move(
            &writer,
            draft.id,
            draft.revision_id,
            Version::Latest,
            &MoveRequest::new("submit", ""),
        )
        .await
        .expect("submitted");
    let scheduled = schedule::set(
        ctx,
        &pete,
        &Actor::unattended(site.publisher.id),
        &name("content"),
        draft.id,
        Action::Publish,
        later,
        Some(submitted.revision_id),
    )
    .await
    .expect("scheduled")
    .expect("a schedule");
    // Pete then edits the version himself: it is his work now. His own later save of the row
    // moves the schedule along (the existing rule), but the own-work rule is checked again
    // when it runs.
    let mine = ctx.entity_access.update(
        &pete,
        draft.id,
        submitted.revision_id,
        edit("Theirs", false, "his words"),
    );
    let mine = in_a_request_for_tests(&pete, mine).await.expect("edited");
    assert!(!mine.status);
    let pending = schedule::pending_for(ctx, draft.id).await.expect("read");
    assert_eq!(pending[0].base_revision, Some(mine.revision_id), "followed");
    make_due(ctx).await;
    schedule::run_due(ctx).await.expect("ran");
    let (state, _) = outcome(ctx, scheduled.id).await;
    assert_eq!(state, "skipped");
    assert!(!site.row(draft.id).await.status);
}

// -- stage set changes ---------------------------------------------------------------------

#[corlith_db::test]
async fn stage_sets_are_checked_and_need_their_permission(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = &site.ctx;
    // Defining stages is restricted.
    let mut other = editorial();
    other.name = name("other");
    other.subtypes.clear();
    let denied = stages::config::save(
        ctx,
        &Actor::unattended(site.publisher.id),
        other.clone(),
        true,
    )
    .await
    .expect_err("not theirs");
    assert!(matches!(denied, Error::AccessDenied(_)), "{denied:?}");
    // A content type in two sets, or one that does not exist.
    for subtypes in [vec![name("report")], vec![name("ghost")]] {
        let mut set = other.clone();
        set.subtypes = subtypes;
        assert!(matches!(
            stages::config::save(ctx, &Actor::testing_operator(), set, true).await,
            Err(Error::Validation(_))
        ));
    }
    // A set that fails its own checks.
    let mut broken = other.clone();
    broken.start = name("published");
    assert!(matches!(
        stages::config::save(ctx, &Actor::testing_operator(), broken, true).await,
        Err(Error::Validation(_))
    ));
    // The move permissions are declared, and retired with their move.
    stages::config::save(ctx, &Actor::testing_operator(), other.clone(), true)
        .await
        .expect("saved");
    assert!(ctx.permissions.get("stage_move.other.submit").is_some());
    role(ctx, "submitter", &["stage_move.other.submit"]).await;
    let mut fewer = other.clone();
    fewer.moves.retain(|mv| mv.name.as_str() != "submit");
    stages::config::save(ctx, &Actor::testing_operator(), fewer, false)
        .await
        .expect("saved");
    let grants = ctx.roles.permissions_of("submitter").await.expect("grants");
    assert!(
        !grants.iter().any(|g| g == "stage_move.other.submit"),
        "{grants:?}"
    );
    assert!(ctx.permissions.get("stage_move.other.submit").is_none());
}

#[corlith_db::test]
async fn a_stage_set_change_never_contradicts_the_items_in_its_stages(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = &site.ctx;
    let writer = site.as_user(&site.writer).await;
    let draft = site.draft("In review").await;
    ctx.entity_access
        .make_move(
            &writer,
            draft.id,
            draft.revision_id,
            Version::Latest,
            &MoveRequest::new("submit", ""),
        )
        .await
        .expect("submitted");
    let live = site.published("Live").await;
    ctx.entity_access
        .update(
            &writer,
            live.id,
            live.revision_id,
            edit("Pending", false, "x"),
        )
        .await
        .expect("pending");

    // Removing a stage in use, or making it live: refused, on save and on import.
    let mut removed = editorial();
    removed
        .stages
        .retain(|stage| stage.name.as_str() != "in_review");
    removed.moves.retain(|mv| {
        mv.to.as_str() != "in_review" && !mv.from.iter().any(|f| f.as_str() == "in_review")
    });
    let mut made_live = editorial();
    for stage in &mut made_live.stages {
        if stage.name.as_str() == "in_review" {
            stage.live = true;
        }
    }
    made_live.moves.retain(|mv| mv.name.as_str() != "submit");
    let mut unassigned = editorial();
    unassigned.subtypes.clear();
    for (why, set) in [
        ("a stage in use removed", removed),
        ("a stage in use made live", made_live),
        (
            "a content type with a pending version taken out",
            unassigned,
        ),
    ] {
        let saved = stages::config::save(ctx, &Actor::testing_operator(), set.clone(), false).await;
        assert!(
            matches!(saved, Err(Error::Validation(_))),
            "{why}: {saved:?}"
        );
        let imported = governance::import_config(
            ctx,
            &Actor::testing_operator(),
            with_changes(
                ctx,
                &[(
                    "stage_set.editorial",
                    Some(serde_json::to_value(&set).expect("json")),
                )],
            )
            .await,
            false,
        )
        .await;
        assert!(imported.is_err(), "{why}: imported");
    }
    // Deleting the set while items are in its stages: refused, by hand and by an import.
    assert!(matches!(
        stages::config::delete(ctx, &Actor::testing_operator(), "editorial").await,
        Err(Error::Validation(_))
    ));
    assert!(
        governance::import_config(
            ctx,
            &Actor::testing_operator(),
            with_changes(ctx, &[("stage_set.editorial", None)]).await,
            false,
        )
        .await
        .is_err()
    );
    // Nothing became public.
    assert!(!site.row(draft.id).await.status);
    assert_eq!(site.row(draft.id).await.stage.as_deref(), Some("in_review"));
}

#[corlith_db::test]
async fn assigning_a_set_settles_existing_items_without_publishing_any(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("memo"), "Memo").with_field(FieldDefinition::new(
                name("body"),
                "Body",
                name("text"),
            )),
        )
        .await
        .expect("subtype");
    role(
        ctx,
        "editor",
        &[
            "content.memo.create",
            "content.memo.edit_any",
            "content.view_unpublished",
        ],
    )
    .await;
    let editor = user(ctx, "eddie", &["editor"]).await;
    let editor = principal(ctx, Some(&editor)).await;
    let public = ctx
        .entity_access
        .create(
            &editor,
            name("content"),
            name("memo"),
            edit("Public", true, "x"),
        )
        .await
        .expect("published before stages");
    let private = ctx
        .entity_access
        .create(
            &editor,
            name("content"),
            name("memo"),
            edit("Private", false, "x"),
        )
        .await
        .expect("draft before stages");
    let mut set = editorial();
    set.subtypes = vec![name("memo")];
    // Through an import, as a deployment would.
    governance::import_config(
        ctx,
        &Actor::testing_operator(),
        with_changes(
            ctx,
            &[(
                "stage_set.editorial",
                Some(serde_json::to_value(&set).expect("json")),
            )],
        )
        .await,
        false,
    )
    .await
    .expect("imported");
    let public = ctx.entities.get_raw(public.id).await.expect("row");
    let private = ctx.entities.get_raw(private.id).await.expect("row");
    assert!(public.status);
    assert_eq!(public.stage.as_deref(), Some("published"));
    assert!(!private.status);
    assert_eq!(private.stage.as_deref(), Some("draft"));
    // From now on the editor (no moves) cannot publish the draft.
    let refused = ctx
        .entity_access
        .update(
            &editor,
            private.id,
            private.revision_id,
            edit("Private", true, "x"),
        )
        .await
        .expect("saved");
    assert!(!refused.status);
    let found = ctx
        .entity_access
        .query(
            &editor,
            corlith_entity::EntityQuery::new(name("content"))
                .restrict(Restriction::Stages(vec!["draft".into()])),
        )
        .await
        .expect("query");
    assert_eq!(found.total, 1);
}

/// Forty-third review AJ16: an item keeps its stage when its type stops having stages, and the
/// record at the sink was left to a stage move that no longer happens.
#[corlith_db::test]
async fn publishing_is_recorded_once_a_type_has_no_stages_any_more(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = &site.ctx;
    let published = site.published("Once staged").await;
    let mut set = editorial();
    set.subtypes = Vec::new();
    stages::config::save(ctx, &Actor::testing_operator(), set, false)
        .await
        .expect("no type left in stages");
    assert!(site.row(published.id).await.stage.is_some());
    let unpublished = async || {
        corlith_kernel::revisions::carry_out(ctx)
            .await
            .expect("carried out");
        let query = governance::AuditQuery {
            action: Some("content.unpublish".into()),
            limit: 50,
            ..governance::AuditQuery::default()
        };
        governance::audit_log(ctx, &query)
            .await
            .expect("audit log")
            .entries
    };
    let before = unpublished().await.len();
    let publisher = site.as_user(&site.publisher).await;
    let saved = ctx
        .entity_access
        .update(
            &publisher,
            published.id,
            published.revision_id,
            edit("Once staged", false, "one"),
        )
        .await
        .expect("taken down");
    let records = unpublished().await;
    assert_eq!(records.len(), before + 1, "{records:?}");
    assert_eq!(
        records[0].summary["revision"],
        saved.revision_id.to_string()
    );
}

/// Seventy-ninth review BT16: what a hook handler publishes while the stage engine saves a new item
/// is not the engine's own write, so no move records it: the record at the sink does. (The item is
/// of a type without stages, which the guard of staged types lets through.)
#[corlith_db::test]
async fn what_a_hook_publishes_during_a_move_is_recorded(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = &site.ctx;
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("memo"), "Memo"),
        )
        .await
        .expect("subtype");
    let made: Arc<Mutex<Option<Uuid>>> = Arc::default();
    {
        let (inner, made) = (ctx.clone(), Arc::clone(&made));
        ctx.hooks.register(
            "entity.content.report.inserted",
            "test",
            0,
            handler_fn(move |_: Value| {
                let (ctx, made) = (inner.clone(), Arc::clone(&made));
                async move {
                    let memo = corlith_entity::NewEntity::new(
                        name("content"),
                        name("memo"),
                        EntityData::new("Beside it").published(true),
                    )
                    .in_stage(Some("published".into()));
                    let memo = ctx
                        .entities
                        .create(memo, corlith_entity::RevisionMeta::default())
                        .await?;
                    *made.lock().expect("lock") = Some(memo.id);
                    Ok(Value::Null)
                }
            }),
        );
    }
    let publisher = site.as_user(&site.publisher).await;
    let outer = ctx
        .entity_access
        .create_moving(
            &publisher,
            name("content"),
            name("report"),
            edit("Outer", false, "x"),
            Some(&MoveRequest::new("direct", "")),
        )
        .await
        .expect("published");
    let made = made.lock().expect("lock").expect("the hook ran");
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    let query = AuditQuery {
        action: Some("content.publish".into()),
        limit: 50,
        ..AuditQuery::default()
    };
    let records = audit_log(ctx, &query).await.expect("audit log").entries;
    let of = |id: Uuid| {
        let of = |record: &&governance::AuditEntry| record.summary["item"] == id.to_string();
        records.iter().filter(of).count()
    };
    assert_eq!(of(made), 1, "nobody else records it: {records:?}");
    assert_eq!(of(outer.id), 0, "the move is its record");
}

#[corlith_db::test]
async fn the_review_queue_lists_what_one_may_move_and_see(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = &site.ctx;
    let writer = site.as_user(&site.writer).await;
    let pete = site.as_user(&site.publisher).await;
    let reader = site.as_user(&site.reader).await;
    let draft = site.draft("Waiting").await;
    ctx.entity_access
        .make_move(
            &writer,
            draft.id,
            draft.revision_id,
            Version::Latest,
            &MoveRequest::new("submit", ""),
        )
        .await
        .expect("submitted");
    let live = site.published("Live").await;
    ctx.entity_access
        .update(
            &writer,
            live.id,
            live.revision_id,
            edit("Live v2", false, "x"),
        )
        .await
        .expect("pending");
    let queue = ctx.entity_access.review_queue(&pete).await.expect("queue");
    let ids: Vec<Uuid> = queue.iter().map(|item| item.id).collect();
    assert!(ids.contains(&draft.id), "{queue:?}");
    assert!(ids.contains(&live.id), "{queue:?}");
    let pending = queue
        .iter()
        .find(|item| item.id == live.id)
        .expect("listed");
    assert!(pending.pending);
    assert_eq!(pending.title, "Live v2");
    assert!(
        ctx.entity_access
            .review_queue(&reader)
            .await
            .expect("queue")
            .is_empty()
    );
}

async fn with_changes(ctx: &AppContext, changes: &[(&str, Option<Value>)]) -> Documents {
    let mut all: BTreeMap<String, Value> =
        corlith_kernel::config_transfer::export_documents(ctx, &Actor::testing_operator())
            .await
            .expect("export");
    for (document, value) in changes {
        match value {
            Some(value) => all.insert((*document).to_owned(), value.clone()),
            None => all.remove(*document),
        };
    }
    let dir = tempfile::tempdir().expect("dir");
    for (document, value) in &all {
        std::fs::write(
            dir.path().join(format!("{document}.yml")),
            serde_yaml_ng::to_string(value).expect("yaml"),
        )
        .expect("written");
    }
    Documents::from_dir(dir.path()).expect("documents")
}

// -- a decision made once per request is reused only for the same question -----------------

/// A published item of the staged subtype with a pending version, made by a publisher.
async fn live_with_pending(site: &Site) -> Entity {
    let publisher = site.as_user(&site.publisher).await;
    let live = site
        .ctx
        .entity_access
        .create_moving(
            &publisher,
            name("content"),
            name("report"),
            edit("Live", false, "one"),
            Some(&MoveRequest::new("direct", "")),
        )
        .await
        .expect("published");
    site.ctx
        .entity_access
        .update(
            &publisher,
            live.id,
            live.revision_id,
            edit("Secret plan", false, "two"),
        )
        .await
        .expect("pending");
    site.row(live.id).await
}

#[corlith_db::test]
async fn attack_a_decision_on_the_published_row_is_not_reused_for_its_unpublished_copy(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = &site.ctx;
    let row = live_with_pending(&site).await;
    assert!(row.status && row.pending.is_some());
    let reader = site.as_user(&site.reader).await;
    let access = &ctx.entity_access;
    let (published, unpublished, stage) =
        corlith_kernel::EntityAccess::deciding_once_for_tests(async {
            let published = access
                .allows(
                    &reader,
                    corlith_kernel::Operation::View,
                    &corlith_kernel::Target::entity(&row),
                )
                .await
                .expect("decided");
            let unpublished = access
                .may_view_unpublished(&reader, &row)
                .await
                .expect("decided");
            let stage = access
                .item_stage(&reader, &row)
                .await
                .expect("state")
                .expect("staged");
            (published, unpublished, stage)
        })
        .await;
    // Whoever may view published content only sees the published row, never its pending
    // version, however many questions one request asks.
    assert!(published);
    assert!(!unpublished);
    assert!(stage.pending.is_none());
    assert_eq!(stage.latest_revision_id, row.revision_id);
}

#[corlith_db::test]
async fn attack_unsaved_items_of_two_subtypes_are_decided_separately(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = &site.ctx;
    let memo = Subtype::new(name("content"), name("memo"), "Memo");
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), memo.clone())
        .await
        .expect("subtype");
    let report = Subtype::new(name("content"), name("report"), "Report");
    // The writer may create reports, not memos.
    let writer = site.as_user(&site.writer).await;
    let unsaved_report = corlith_kernel::display::unsaved_item(&report, &writer);
    let unsaved_memo = corlith_kernel::display::unsaved_item(&memo, &writer);
    let access = &ctx.entity_access;
    let create = corlith_kernel::Operation::Create;
    let (report_allowed, memo_allowed) =
        corlith_kernel::EntityAccess::deciding_once_for_tests(async {
            let report_allowed = access
                .allows(
                    &writer,
                    create,
                    &corlith_kernel::Target::entity(&unsaved_report),
                )
                .await
                .expect("decided");
            let memo_allowed = access
                .allows(
                    &writer,
                    create,
                    &corlith_kernel::Target::entity(&unsaved_memo),
                )
                .await
                .expect("decided");
            (report_allowed, memo_allowed)
        })
        .await;
    assert!(report_allowed);
    assert!(!memo_allowed);
}

#[corlith_db::test]
async fn a_decision_is_made_again_after_the_item_changes_in_the_same_request(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = &site.ctx;
    let publisher = site.as_user(&site.publisher).await;
    let live = ctx
        .entity_access
        .create_moving(
            &publisher,
            name("content"),
            name("report"),
            edit("Live", false, "one"),
            Some(&MoveRequest::new("direct", "")),
        )
        .await
        .expect("published");
    let reader = site.as_user(&site.reader).await;
    let access = &ctx.entity_access;
    let view = corlith_kernel::Operation::View;
    let (before, after, stale_copy) =
        corlith_kernel::EntityAccess::deciding_once_for_tests(async {
            let row = site.row(live.id).await;
            let before = access
                .allows(&reader, view, &corlith_kernel::Target::entity(&row))
                .await
                .expect("decided");
            // Unpublished in the same request.
            access
                .make_move(
                    &publisher,
                    live.id,
                    row.revision_id,
                    Version::Live,
                    &MoveRequest::new("retire", "Out of date"),
                )
                .await
                .expect("retired");
            let retired = site.row(live.id).await;
            let after = access
                .allows(&reader, view, &corlith_kernel::Target::entity(&retired))
                .await
                .expect("decided");
            // The same revision with another status is another question, too.
            let mut copy = row.clone();
            copy.status = false;
            let stale_copy = access
                .allows(&reader, view, &corlith_kernel::Target::entity(&copy))
                .await
                .expect("decided");
            (before, after, stale_copy)
        })
        .await;
    assert!(before);
    assert!(!after);
    assert!(!stale_copy);
}

#[corlith_db::test]
async fn a_decision_never_crosses_principals_or_tasks(db: Db) {
    let app = app(db).await;
    let site = Site::new(app.context().clone()).await;
    let ctx = &site.ctx;
    let publisher = site.as_user(&site.publisher).await;
    let live = ctx
        .entity_access
        .create_moving(
            &publisher,
            name("content"),
            name("report"),
            edit("Live", false, "one"),
            Some(&MoveRequest::new("direct", "")),
        )
        .await
        .expect("published");
    let row = site.row(live.id).await;
    let asked = Arc::new(Mutex::new(0_usize));
    let counter = asked.clone();
    ctx.hooks.register(
        "entity.content.report.access",
        "test",
        0,
        handler_fn(move |payload: Value| {
            let counter = counter.clone();
            async move {
                if payload["operation"] == json!("view") {
                    *counter.lock().expect("counter") += 1;
                }
                Ok(Value::Null)
            }
        }),
    );
    let reader = site.as_user(&site.reader).await;
    let writer = site.as_user(&site.writer).await;
    let access = ctx.entity_access.clone();
    let view = corlith_kernel::Operation::View;
    corlith_kernel::EntityAccess::deciding_once_for_tests(async {
        let target = corlith_kernel::Target::entity(&row);
        assert!(
            access
                .allows(&reader, view, &target)
                .await
                .expect("decided")
        );
        assert!(
            access
                .allows(&reader, view, &target)
                .await
                .expect("decided")
        );
        assert_eq!(
            *asked.lock().expect("counter"),
            1,
            "asked once for one principal"
        );
        assert!(
            access
                .allows(&writer, view, &target)
                .await
                .expect("decided")
        );
        assert_eq!(
            *asked.lock().expect("counter"),
            2,
            "another principal is asked"
        );
        let (spawned_access, spawned_reader, spawned_row) =
            (access.clone(), reader.clone(), row.clone());
        tokio::spawn(async move {
            spawned_access
                .allows(
                    &spawned_reader,
                    view,
                    &corlith_kernel::Target::entity(&spawned_row),
                )
                .await
                .expect("decided")
        })
        .await
        .expect("joined");
        assert_eq!(
            *asked.lock().expect("counter"),
            3,
            "a spawned task decides anew"
        );
    })
    .await;
}
