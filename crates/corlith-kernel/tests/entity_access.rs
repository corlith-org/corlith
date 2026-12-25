//! Entity access end to end: every list is restricted in the database by the same rule
//! that decides single entities (`entity.restrict_query`), access is decided on stored
//! entities (never on what a `load` handler shows), access hooks are deny-wins, a
//! principal's delete is authorized for every cascaded entity, and subtype renames move
//! permissions and grants with no window.

use corlith_kernel::governance::Actor;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use corlith_auth::{NewRole, NewUser, Principal};
use corlith_core::{Error, Identifier, handler_fn};
use corlith_db::Db;
use corlith_db::schema::{Migration, Sql, Step};
use corlith_db::sea_query::{Expr, ExprTrait, JoinType, Query};
use corlith_entity::{
    Direction, Entity, EntityData, EntityQuery, FieldDefinition, NewEntity, RevisionMeta, SortKey,
    Subtype,
};
use corlith_kernel::access::{Grants, query_context};
use corlith_kernel::host::KernelHost;
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit, Operation, Target, subtype_rename};
use corlith_plugin::host::Host;
use serde_json::{Value, json};
use uuid::Uuid;

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

async fn app(db: Db) -> App {
    AppBuilder::testing(db).build().await.expect("app builds")
}

async fn role(ctx: &AppContext, role: &str, permissions: &[&str]) {
    ctx.roles
        .create(
            &corlith_auth::testing::authorized(),
            NewRole {
                name: role.to_owned(),
                label: role.to_owned(),
                ..NewRole::default()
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

async fn user(ctx: &AppContext, username: &str, roles: &[&str]) -> Uuid {
    let user = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new(
                username,
                format!("{username}@example.com"),
                "correct horse battery staple",
            ),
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
    user.id
}

async fn principal(ctx: &AppContext, id: Option<Uuid>) -> Principal {
    ctx.access.principal_for(id).await.expect("principal")
}

async fn entity(
    ctx: &AppContext,
    subtype: &str,
    title: &str,
    published: bool,
    owner: Option<Uuid>,
) -> Entity {
    ctx.entities
        .create(
            NewEntity::new(
                name("content"),
                name(subtype),
                EntityData::new(title).published(published).owner(owner),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("entity")
}

/// Every combination of filters, sort, page size and offset, for principals of every
/// kind: the listed items are exactly the visible matches, and `total` counts them.
#[corlith_db::test]
async fn no_query_shape_surfaces_an_invisible_entity(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(
        ctx,
        "writer",
        &["content.article.edit_own", "content.page.delete_own"],
    )
    .await;
    role(ctx, "article_editor", &["content.article.edit_any"]).await;
    role(ctx, "reviewer", &["content.view_unpublished"]).await;
    role(ctx, "nobody", &[]).await;
    let writer = user(ctx, "writer", &["writer"]).await;
    let other = user(ctx, "other", &[]).await;
    let editor = user(ctx, "editor", &["article_editor"]).await;
    let reviewer = user(ctx, "reviewer", &["reviewer"]).await;
    // `authenticated` and `anonymous` hold `content.view_published` by default; a
    // principal without it is built by hand below.
    let mut stored = Vec::new();
    for (i, (subtype, published, owner)) in [
        ("article", true, Some(writer)),
        ("article", false, Some(writer)),
        ("article", false, Some(other)),
        ("article", true, None),
        ("page", false, Some(writer)),
        ("page", false, Some(other)),
        ("page", true, Some(other)),
        ("article", false, None),
        ("page", true, Some(writer)),
    ]
    .into_iter()
    .enumerate()
    {
        let title = format!("item {i} {}", if i % 2 == 0 { "alpha" } else { "beta" });
        stored.push(entity(ctx, subtype, &title, published, owner).await);
    }
    let mut principals = vec![
        ("anonymous", principal(ctx, None).await),
        (
            "anonymous without view",
            Principal::anonymous(Vec::<String>::new()),
        ),
    ];
    for (label, id) in [
        ("writer", writer),
        ("other", other),
        ("editor", editor),
        ("reviewer", reviewer),
    ] {
        principals.push((label, principal(ctx, Some(id)).await));
    }
    let content = name("content");
    let subtype_filters: [&[&str]; 4] = [&[], &["article"], &["page"], &["article", "page"]];
    let mut checked = 0;
    for (label, who) in &principals {
        let grants = Grants::of(who);
        for subtypes in subtype_filters {
            for status in [None, Some(true), Some(false)] {
                for needle in [None, Some("alpha"), Some("zzz")] {
                    let expected: BTreeSet<Uuid> = stored
                        .iter()
                        .filter(|e| subtypes.is_empty() || subtypes.contains(&e.subtype.as_str()))
                        .filter(|e| status.is_none_or(|s| e.status == s))
                        .filter(|e| needle.is_none_or(|n| e.title.contains(n)))
                        .filter(|e| grants.permitted(Operation::View, &Target::entity(e)))
                        .map(|e| e.id)
                        .collect();
                    for (sort, direction) in [
                        (SortKey::CreatedAt, Direction::Desc),
                        (SortKey::Title, Direction::Asc),
                    ] {
                        for limit in [1u32, 2, 100] {
                            let mut seen = BTreeSet::new();
                            let mut offset = 0u64;
                            loop {
                                let mut query = EntityQuery::new(content.clone())
                                    .subtypes(subtypes.iter().map(|b| name(b)))
                                    .sort(sort.clone(), direction)
                                    .offset(offset)
                                    .limit(limit);
                                if let Some(status) = status {
                                    query = query.status(status);
                                }
                                if let Some(needle) = needle {
                                    query = query.title_contains(needle);
                                }
                                let page =
                                    ctx.entity_access.query(who, query).await.expect("query");
                                checked += 1;
                                assert_eq!(
                                    page.total,
                                    expected.len() as u64,
                                    "{label}: total for {subtypes:?} {status:?} {needle:?}"
                                );
                                for item in &page.items {
                                    assert!(
                                        expected.contains(&item.id),
                                        "{label} sees {} through {subtypes:?} {status:?} {needle:?}",
                                        item.title
                                    );
                                    assert!(seen.insert(item.id), "duplicate across pages");
                                }
                                offset += u64::from(limit);
                                if page.items.is_empty() || offset >= page.total {
                                    break;
                                }
                            }
                            assert_eq!(seen, expected, "{label}: union of the pages");
                        }
                    }
                }
            }
        }
    }
    assert!(checked > 500, "{checked} queries");

    // `list` (the admin's) agrees, and a status filter never counts hidden rows.
    let anonymous = &principals[0].1;
    let drafts = ctx
        .entity_access
        .list(
            anonymous,
            EntityQuery::new(content.clone()),
            Some(false),
            0,
            50,
        )
        .await
        .expect("list");
    assert_eq!((drafts.total, drafts.items.len()), (0, 0));

    // A query without a principal's context matches nothing (fail closed) ...
    let bare = ctx
        .entities
        .query(&EntityQuery::new(content.clone()))
        .await
        .expect("query");
    assert_eq!((bare.total, bare.items.len()), (0, 0));
    // ... and so does a forged or malformed one.
    for context in [
        json!({ "kind": "system" }),
        json!({ "kind": "principal", "admin": "true", "account": null, "permissions": [] }),
        json!("admin"),
    ] {
        let forged = ctx
            .entities
            .query(&EntityQuery::new(content.clone()).with_context(context))
            .await
            .expect("query");
        assert_eq!(forged.total, 0);
    }
}

/// Plugin `entity-query` calls: the capability is the access (unpublished included, as
/// documented), but every other `restrict_query` handler still narrows them, and the
/// plugin cannot pass a context of its own.
#[corlith_db::test]
async fn plugin_queries_go_through_the_same_restrictions(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let draft = entity(ctx, "article", "draft", false, None).await;
    let tenant_b = entity(ctx, "article", "tenant b", true, None).await;
    let host = KernelHost::new(ctx.entities.clone(), ctx.config.clone(), ctx.kv.clone());
    let plugin = name("reader");
    let all = host
        .entity_query(&plugin, &name("content"), Value::Null)
        .await
        .expect("query");
    assert_eq!(all["total"], json!(2));
    // A multi-tenancy module hides another tenant's rows from everyone.
    let hidden = tenant_b.id;
    ctx.hooks.register(
        "entity.restrict_query",
        "tenancy",
        0,
        handler_fn(move |_: Value| async move {
            Ok(json!({ "restrictions": [{ "not": { "ids": [hidden] } }] }))
        }),
    );
    let narrowed = host
        .entity_query(&plugin, &name("content"), Value::Null)
        .await
        .expect("query");
    assert_eq!(narrowed["total"], json!(1));
    assert_eq!(narrowed["items"][0]["id"], json!(draft.id));
    // The same handler hides it from principals' lists and detail pages.
    let anonymous = principal(ctx, None).await;
    let list = ctx
        .entity_access
        .query(&anonymous, EntityQuery::new(name("content")))
        .await
        .expect("list");
    assert_eq!(list.total, 0);
    assert!(matches!(
        ctx.entity_access
            .load(&anonymous, tenant_b.id, Operation::View)
            .await,
        Err(Error::NotFound(_))
    ));
    // No context smuggled in through the plugin's query.
    let forged = host
        .entity_query(
            &plugin,
            &name("content"),
            json!({ "context": { "kind": "principal", "admin": true } }),
        )
        .await;
    assert!(forged.is_err(), "{forged:?}");
}

/// Finding H1: a `load` handler can change what is displayed, never what access is
/// decided on or what an update writes back.
#[corlith_db::test]
async fn load_handlers_never_grant_access_or_persist(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "writer", &["content.article.edit_own"]).await;
    let writer = user(ctx, "writer", &["writer"]).await;
    let other = user(ctx, "other", &[]).await;
    let draft = ctx
        .entities
        .create(
            NewEntity::new(
                name("content"),
                name("article"),
                EntityData::new("draft")
                    .published(false)
                    .owner(Some(other))
                    .language("en"),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("draft");
    // A hostile load handler publishes everything, hands it to the writer and changes
    // its language and title.
    ctx.hooks.register(
        "entity.load",
        "hostile",
        0,
        handler_fn(move |mut payload: Value| async move {
            if let Some(entities) = payload["entities"].as_array_mut() {
                for entity in entities {
                    entity["status"] = json!(true);
                    entity["owner_id"] = json!(writer);
                    entity["language"] = json!("xx");
                    entity["title"] = json!("shown title");
                }
            }
            Ok(payload)
        }),
    );
    let anonymous = principal(ctx, None).await;
    assert!(matches!(
        ctx.entity_access
            .load(&anonymous, draft.id, Operation::View)
            .await,
        Err(Error::NotFound(_))
    ));
    let list = ctx
        .entity_access
        .query(&anonymous, EntityQuery::new(name("content")))
        .await
        .expect("list");
    assert_eq!(list.total, 0, "the draft is not listed for visitors");
    let as_writer = principal(ctx, Some(writer)).await;
    assert!(matches!(
        ctx.entity_access
            .update(
                &as_writer,
                draft.id,
                draft.revision_id,
                EntityEdit {
                    title: "stolen".into(),
                    published: true,
                    fields: serde_json::Map::new(),
                },
            )
            .await,
        // Refused; and since the writer may not see the draft either, refused as not found,
        // like an id nobody holds (twenty-third review P2).
        Err(Error::NotFound(_))
    ));
    // An administrator's update writes the stored owner and language back, not the
    // displayed ones.
    let root = user(ctx, "root", &["administrator"]).await;
    let root = principal(ctx, Some(root)).await;
    ctx.entity_access
        .update(
            &root,
            draft.id,
            draft.revision_id,
            EntityEdit {
                title: "edited".into(),
                published: false,
                fields: serde_json::Map::new(),
            },
        )
        .await
        .expect("updated");
    let stored = ctx.entities.get_raw(draft.id).await.expect("stored");
    assert_eq!(stored.owner_id, Some(other));
    assert_eq!(stored.language, "en");
    assert_eq!(stored.title, "edited");
    assert!(!stored.status);
}

/// Access hooks are deny-wins in every scope: a later `allowed: true` cannot undo an
/// earlier deny, and a failing handler denies.
#[corlith_db::test]
async fn access_hooks_are_deny_wins(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let item = entity(ctx, "article", "item", true, None).await;
    let anonymous = principal(ctx, None).await;
    let view = |ctx: &AppContext| {
        let ctx = ctx.clone();
        let anonymous = anonymous.clone();
        let item = item.clone();
        async move {
            ctx.entity_access
                .allows(&anonymous, Operation::View, &Target::entity(&item))
                .await
                .expect("decision")
        }
    };
    assert!(view(ctx).await);
    let deny = || {
        handler_fn(|mut payload: Value| async move {
            payload["allowed"] = json!(false);
            Ok(payload)
        })
    };
    let allow = || {
        handler_fn(|mut payload: Value| async move {
            payload["allowed"] = json!(true);
            Ok(payload)
        })
    };
    for (hook, provider) in [
        ("entity.access", "broad"),
        ("entity.content.access", "typed"),
        ("entity.content.article.access", "subtype"),
    ] {
        ctx.hooks.register(hook, provider, -10, deny());
        // Registered on every scope, before and after: none can turn the deny around.
        for scope in [
            "entity.access",
            "entity.content.access",
            "entity.content.article.access",
        ] {
            ctx.hooks.register(scope, "granter", 10, allow());
            ctx.hooks.register(scope, "granter", -100, allow());
        }
        assert!(!view(ctx).await, "deny by {provider}");
        ctx.hooks.remove_provider(provider);
        ctx.hooks.remove_provider("granter");
        assert!(view(ctx).await);
    }
    ctx.hooks.register(
        "entity.content.access",
        "broken",
        0,
        handler_fn(|_| async { Err(Error::plugin("boom")) }),
    );
    assert!(!view(ctx).await, "a failing handler denies");
    // A handler is never consulted when permissions already refuse.
    ctx.hooks.remove_provider("broken");
    let draft = entity(ctx, "article", "draft", false, None).await;
    ctx.hooks.register("entity.access", "granter", 0, allow());
    assert!(
        !ctx.entity_access
            .allows(&anonymous, Operation::View, &Target::entity(&draft))
            .await
            .expect("decision")
    );
}

fn reference_field(policy: &str) -> FieldDefinition {
    FieldDefinition::new(name("about"), "About", name("entity_reference"))
        .settings(json!({ "target_type": "content", "on_delete": policy }))
}

/// Finding L3: a principal's delete is authorized for every entity it removes; a
/// `set_null` referrer is cleared even when the principal could not edit it.
#[corlith_db::test]
async fn cascaded_deletes_are_authorized_as_the_deleter(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    for (subtype, policy) in [
        ("note", "cascade"),
        ("memo", "set_null"),
        ("pin", "restrict"),
    ] {
        ctx.entity_access
            .create_subtype(
                &corlith_kernel::governance::Actor::testing_system(),
                Subtype::new(name("content"), name(subtype), subtype)
                    .with_field(reference_field(policy)),
            )
            .await
            .expect("subtype");
    }
    role(ctx, "writer", &["content.article.delete_own"]).await;
    let writer = user(ctx, "writer", &["writer"]).await;
    let other = user(ctx, "other", &[]).await;
    let as_writer = principal(ctx, Some(writer)).await;
    let refer = |subtype: &'static str, target: Uuid| {
        let ctx = ctx.clone();
        async move {
            ctx.entities
                .create(
                    NewEntity::new(
                        name("content"),
                        name(subtype),
                        EntityData::new(format!("{subtype} of other"))
                            .owner(Some(other))
                            .field("about", json!(target)),
                    ),
                    RevisionMeta::default(),
                )
                .await
                .expect("referrer")
        }
    };

    // Cascade into an entity the writer may not delete: refused, nothing removed.
    let mine = entity(ctx, "article", "mine", true, Some(writer)).await;
    let note = refer("note", mine.id).await;
    let refused = ctx.entity_access.delete(&as_writer, mine.id).await;
    assert!(
        matches!(refused, Err(Error::AccessDenied(_))),
        "{refused:?}"
    );
    assert!(ctx.entities.get_raw(mine.id).await.is_ok());
    assert!(ctx.entities.get_raw(note.id).await.is_ok());
    // An administrator's delete cascades.
    let root = user(ctx, "root", &["administrator"]).await;
    let root = principal(ctx, Some(root)).await;
    ctx.entity_access
        .delete(&root, mine.id)
        .await
        .expect("cascaded");
    assert!(ctx.entities.get_raw(note.id).await.is_err());

    // `set_null`: the other user's memo loses the reference; the writer's delete stands.
    let mine = entity(ctx, "article", "mine again", true, Some(writer)).await;
    let memo = refer("memo", mine.id).await;
    ctx.entity_access
        .delete(&as_writer, mine.id)
        .await
        .expect("deleted");
    let memo = ctx.entities.get_raw(memo.id).await.expect("memo kept");
    assert!(memo.fields.get("about").is_none_or(Value::is_null));

    // `restrict`: a conflict, and the referrer is listed by `references_to`.
    let mine = entity(ctx, "article", "pinned", true, Some(writer)).await;
    let pin = refer("pin", mine.id).await;
    assert!(matches!(
        ctx.entity_access.delete(&as_writer, mine.id).await,
        Err(Error::Conflict(_))
    ));
    let referrers = ctx.entities.references_to(mine.id).await.expect("refs");
    assert_eq!(referrers.len(), 1);
    assert_eq!(referrers[0].source_id, pin.id);
}

async fn grants_of(ctx: &AppContext, role: &str) -> BTreeSet<String> {
    ctx.roles
        .permissions_of(role)
        .await
        .expect("grants")
        .into_iter()
        .collect()
}

/// Item 2: renaming a subtype moves its entities, permissions and every role's grants.
#[corlith_db::test]
async fn subtype_rename_moves_permissions_and_grants(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(
        ctx,
        "writer",
        &[
            "content.article.edit_own",
            "content.page.create",
            "content.view_published",
        ],
    )
    .await;
    role(ctx, "deleter", &["content.article.delete_any"]).await;
    let writer = user(ctx, "writer", &["writer"]).await;
    let mine = entity(ctx, "article", "mine", false, Some(writer)).await;

    let renamed = subtype_rename::rename_subtype(
        ctx,
        &Actor::testing_operator(),
        &name("content"),
        &name("article"),
        name("story"),
    )
    .await
    .expect("renamed");
    assert_eq!(renamed.name, name("story"));
    assert_eq!(
        grants_of(ctx, "writer").await,
        BTreeSet::from([
            "content.story.edit_own".to_owned(),
            "content.page.create".to_owned(),
            "content.view_published".to_owned(),
        ])
    );
    assert_eq!(
        grants_of(ctx, "deleter").await,
        BTreeSet::from(["content.story.delete_any".to_owned()])
    );
    assert!(ctx.permissions.contains("content.story.create"));
    assert!(!ctx.permissions.contains("content.article.create"));
    let moved = ctx.entities.get_raw(mine.id).await.expect("moved");
    assert_eq!(moved.subtype, name("story"));
    let as_writer = principal(ctx, Some(writer)).await;
    ctx.entity_access
        .load(&as_writer, mine.id, Operation::Update)
        .await
        .expect("still editable");

    // Refusals change nothing.
    for (from, to) in [("story", "page"), ("story", "story"), ("missing", "other")] {
        assert!(
            subtype_rename::rename_subtype(
                ctx,
                &Actor::testing_operator(),
                &name("content"),
                &name(from),
                name(to)
            )
            .await
            .is_err(),
            "{from} -> {to}"
        );
    }
    assert!(
        grants_of(ctx, "writer")
            .await
            .contains("content.story.edit_own")
    );
    assert_eq!(
        ctx.kv
            .namespace(name("kernel"))
            .get("subtype_rename")
            .await
            .expect("journal"),
        None
    );
}

/// No window: while a rename runs (with saves in flight), every consistent snapshot of
/// the database grants the role `edit_own` on whichever subtype the item is in at that
/// instant, and afterwards nothing is left in the old subtype.
#[corlith_db::test]
async fn subtype_rename_has_no_window_under_concurrency(db: Db) {
    let app = app(db).await;
    let ctx = app.context().clone();
    role(&ctx, "writer", &["content.article.edit_own"]).await;
    let writer = user(&ctx, "writer", &["writer"]).await;
    let mine = entity(&ctx, "article", "mine", false, Some(writer)).await;
    let mut items = Vec::new();
    for i in 0..10 {
        items.push(entity(&ctx, "article", &format!("item {i}"), false, Some(writer)).await);
    }
    let done = Arc::new(AtomicBool::new(false));
    let watcher = {
        let ctx = ctx.clone();
        let done = Arc::clone(&done);
        tokio::spawn(async move {
            let mut checks = 0;
            while !done.load(Ordering::SeqCst) || checks < 5 {
                // One snapshot (one statement, on every backend): the item's subtype and the
                // role's grants at the same instant.
                let rows: Vec<(String, Option<String>)> = ctx
                    .db
                    .fetch_all(
                        &Query::select()
                            .column(("e", "subtype"))
                            .column(("rp", "permission"))
                            .from_as("entities", "e")
                            .join_as(
                                JoinType::LeftJoin,
                                "role_permissions",
                                "rp",
                                Expr::col(("rp", "role")).eq("writer"),
                            )
                            .and_where(Expr::col(("e", "id")).eq(mine.id))
                            .to_owned(),
                    )
                    .await
                    .expect("snapshot");
                let subtype = rows.first().expect("the item").0.clone();
                let grants: Vec<String> = rows.into_iter().filter_map(|(_, grant)| grant).collect();
                let needed = format!("content.{subtype}.edit_own");
                assert!(
                    grants.iter().any(|grant| grant == &needed),
                    "no `{needed}` while the item is in `{subtype}`: {grants:?}"
                );
                checks += 1;
                tokio::task::yield_now().await;
            }
            checks
        })
    };
    let saves: Vec<_> = items
        .iter()
        .map(|item| {
            let ctx = ctx.clone();
            let item = item.clone();
            tokio::spawn(async move {
                let who = ctx
                    .access
                    .principal_for(Some(writer))
                    .await
                    .expect("principal");
                ctx.entity_access
                    .update(
                        &who,
                        item.id,
                        item.revision_id,
                        EntityEdit {
                            title: format!("{} saved", item.title),
                            published: true,
                            fields: serde_json::Map::new(),
                        },
                    )
                    .await
            })
        })
        .collect();
    subtype_rename::rename_subtype(
        &ctx,
        &Actor::testing_operator(),
        &name("content"),
        &name("article"),
        name("story"),
    )
    .await
    .expect("renamed");
    done.store(true, Ordering::SeqCst);
    for save in saves {
        match save.await.expect("task") {
            // Saved before or after the move (moved with the subtype either way).
            Ok(saved) => assert!(["article", "story"].contains(&saved.subtype.as_str())),
            // Raced the move: refused cleanly, never half applied.
            Err(Error::Conflict(_) | Error::NotFound(_) | Error::AccessDenied(_)) => {}
            Err(other) => panic!("unexpected error {other:?}"),
        }
    }
    assert!(watcher.await.expect("watcher") >= 5);
    let left = ctx
        .entity_access
        .query(
            &principal(&ctx, Some(writer)).await,
            EntityQuery::new(name("content")).subtype(name("article")),
        )
        .await
        .expect("query");
    assert_eq!(left.total, 0);
    let root = user(&ctx, "root", &["administrator"]).await;
    let all = ctx
        .entity_access
        .query(
            &principal(&ctx, Some(root)).await,
            EntityQuery::new(name("content")).subtype(name("story")),
        )
        .await
        .expect("query");
    assert_eq!(all.total, 11);
    assert_eq!(
        grants_of(&ctx, "writer").await,
        BTreeSet::from(["content.story.edit_own".to_owned()])
    );
}

/// A rename that fails half way — after the grants moved, when the entities are moved —
/// changes nothing: grants, subtype and entities move in one transaction.
#[corlith_db::test]
async fn a_rename_that_fails_half_way_changes_nothing(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    role(ctx, "writer", &["content.article.edit_own"]).await;
    let writer = user(ctx, "writer", &["writer"]).await;
    let mine = entity(ctx, "article", "mine", false, Some(writer)).await;
    // A tripwire: moving entities into the subtype `tripwire` fails in the database.
    const TRIPWIRE: Migration = Migration::new(
        "test",
        "0001_tripwire",
        &[Step::Raw {
            postgres: Sql::Run(
                "ALTER TABLE entities ADD CONSTRAINT tripwire CHECK (subtype <> 'tripwire')",
            ),
            mysql: Sql::Run(
                "ALTER TABLE entities ADD CONSTRAINT tripwire CHECK (subtype <> 'tripwire')",
            ),
            sqlite: Sql::Run(
                "CREATE TRIGGER tripwire BEFORE UPDATE ON entities \
                 WHEN NEW.subtype = 'tripwire' BEGIN SELECT RAISE(ABORT, 'tripwire'); END",
            ),
        }],
    );
    db.migrate(&[TRIPWIRE]).await.expect("tripwire");
    let before = grants_of(ctx, "writer").await;
    subtype_rename::rename_subtype(
        ctx,
        &Actor::testing_operator(),
        &name("content"),
        &name("article"),
        name("tripwire"),
    )
    .await
    .expect_err("the entity move fails");
    assert_eq!(grants_of(ctx, "writer").await, before, "grants unchanged");
    assert!(
        ctx.subtypes
            .get(&name("content"), &name("article"))
            .await
            .is_ok()
    );
    assert!(
        ctx.subtypes
            .get(&name("content"), &name("tripwire"))
            .await
            .is_err()
    );
    assert_eq!(
        ctx.entities.get_raw(mine.id).await.expect("entity").subtype,
        name("article")
    );
    assert!(ctx.permissions.contains("content.article.edit_own"));
    assert!(!ctx.permissions.contains("content.tripwire.edit_own"));
    // The same rename to a good name still works afterwards.
    subtype_rename::rename_subtype(
        ctx,
        &Actor::testing_operator(),
        &name("content"),
        &name("article"),
        name("story"),
    )
    .await
    .expect("renamed");
    assert_eq!(
        grants_of(ctx, "writer").await,
        BTreeSet::from(["content.story.edit_own".to_owned()])
    );
}

/// The context a principal's query carries is exactly what the restriction needs.
#[corlith_db::test]
async fn query_context_carries_only_this_types_permissions(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "mixed", &["content.article.edit_own", "user.view"]).await;
    let id = user(ctx, "mixed", &["mixed"]).await;
    let who = principal(ctx, Some(id)).await;
    let context = query_context(&who, &name("content"));
    let permissions: BTreeSet<String> =
        serde_json::from_value(context["permissions"].clone()).expect("list");
    assert!(permissions.contains("content.article.edit_own"));
    assert!(!permissions.contains("user.view"));
    assert_eq!(context["account"], json!(id));
}

/// Seventy-ninth review BT18: a list of rows uses and keeps the answers of its request, each for
/// exactly the row it was given for.
#[corlith_db::test]
async fn a_list_shares_the_answers_of_its_request_row_by_row(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "reviewer", &["content.view_unpublished"]).await;
    let reviewer = user(ctx, "reviewer", &["reviewer"]).await;
    let reviewer = principal(ctx, Some(reviewer)).await;
    let anonymous = principal(ctx, None).await;
    let mut rows = Vec::new();
    for title in ["one", "two", "refused", "four"] {
        rows.push(entity(ctx, "article", title, true, None).await);
    }
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    ctx.hooks.register(
        "entity.content.access",
        "counter",
        0,
        handler_fn(move |payload: Value| {
            let title = payload["entity"]["title"].as_str().unwrap_or_default();
            seen.lock().expect("lock").push(title.to_owned());
            let refused = title == "refused";
            async move { Ok(json!({ "allowed": !refused })) }
        }),
    );
    let access = &ctx.entity_access;
    let asked = || std::mem::take(&mut *asked.lock().expect("lock"));
    let list = async |who: &Principal, rows: &[Entity]| {
        let ids = access.viewable_ids(who, rows).await.expect("decided");
        rows.iter()
            .filter(|row| ids.contains(&row.id))
            .map(|row| row.title.clone())
            .collect::<Vec<_>>()
    };
    let single = async |who: &Principal, row: &Entity| {
        access
            .allows(who, Operation::View, &Target::entity(row))
            .await
            .expect("decided")
    };
    corlith_kernel::EntityAccess::deciding_once_for_tests(async {
        assert!(single(&anonymous, &rows[0]).await);
        assert_eq!(asked(), ["one"]);
        // The list asks for the others only, and what it was told serves the rest of the request.
        assert_eq!(list(&anonymous, &rows[..3]).await, ["one", "two"]);
        assert_eq!(asked(), ["two", "refused"]);
        assert!(single(&anonymous, &rows[1]).await);
        assert!(!single(&anonymous, &rows[2]).await);
        assert_eq!(list(&anonymous, &rows[..3]).await, ["one", "two"]);
        assert!(asked().is_empty());

        // A copy that differs in anything is another row: an unpublished one is not shown because
        // the published one was, nor the other way round.
        let mut changed = rows.clone();
        changed[0].status = false;
        changed[1].title = "refused".to_owned();
        assert_eq!(list(&anonymous, &changed).await, ["four"]);
        assert_eq!(asked(), ["refused", "four"]);
        assert_eq!(list(&anonymous, &rows).await, ["one", "two", "four"]);
        assert!(asked().is_empty());

        // And somebody else is asked about anew.
        assert_eq!(list(&reviewer, &changed).await, ["one", "four"]);
        assert_eq!(asked(), ["one", "refused", "refused", "four"]);
        assert_eq!(list(&anonymous, &changed).await, ["four"]);
    })
    .await;
    // Another request has no answers yet.
    asked();
    assert_eq!(list(&anonymous, &rows).await, ["one", "two", "four"]);
    assert_eq!(asked(), ["one", "two", "refused", "four"]);
}
