//! Term sets and terms at the kernel level, on every backend: terms as ordinary entities of a
//! `term` subtype, the hierarchy checks (no cycles, bounded depth) on every save, whole-tree
//! saves through the editor's own access, delete behaviour, typed new terms behind their
//! permission, and the term page's listing restricted in the query.

use corlith_auth::{NewRole, NewUser, Principal, User};
use corlith_core::{Error, Identifier};
use corlith_db::Db;
use corlith_display::document::EffectiveComponent;
use corlith_display::replies::FormOffer;
use corlith_entity::{Entity, EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::terms::{
    self, MAX_DEPTH, PARENT_FIELD, POSITION_FIELD, TreeEntry, create_typed_terms,
};
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use serde_json::{Value, json};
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

async fn topics(ctx: &AppContext) -> Subtype {
    terms::create_set(
        ctx,
        &Actor::testing_operator(),
        name("topics"),
        "Topics",
        "What it is about",
    )
    .await
    .expect("term set")
}

async fn term(ctx: &AppContext, title: &str, parent: Option<&Entity>) -> Entity {
    let mut data = EntityData::new(title).published(true);
    if let Some(parent) = parent {
        data.fields
            .insert(PARENT_FIELD.to_owned(), json!(parent.id.to_string()));
    }
    ctx.entities
        .create(
            NewEntity::new(name("term"), name("topics"), data),
            RevisionMeta::default(),
        )
        .await
        .expect("term")
}

/// Give `child` the parent `parent` (or none) through the save pipeline.
async fn move_under(
    ctx: &AppContext,
    child: &Entity,
    parent: Option<&Entity>,
) -> Result<Entity, Error> {
    let current = ctx.entities.get_raw(child.id).await.expect("stored");
    ctx.entities
        .edit(
            child.id,
            current.revision_id,
            RevisionMeta::default(),
            |data| {
                match parent {
                    Some(parent) => {
                        data.fields
                            .insert(PARENT_FIELD.to_owned(), json!(parent.id.to_string()));
                    }
                    None => {
                        data.fields.remove(PARENT_FIELD);
                    }
                }
                Ok(())
            },
        )
        .await
}

fn parent_error(error: &Error) -> String {
    match error {
        Error::Validation(errors) => errors.get("fields.parent").join(" "),
        other => panic!("validation expected, got {other}"),
    }
}

#[corlith_db::test]
async fn hierarchy_cycles_and_excess_depth_are_refused_on_every_save(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let set = topics(ctx).await;
    assert!(terms::hierarchical(&set));
    assert_eq!(
        set.field(PARENT_FIELD).map(|f| f.field_type.as_str()),
        Some("entity_reference")
    );
    assert!(set.field(POSITION_FIELD).is_some());
    let a = term(ctx, "A", None).await;
    let b = term(ctx, "B", Some(&a)).await;
    let c = term(ctx, "C", Some(&b)).await;
    // Its own parent, and below its own descendant: refused.
    let error = move_under(ctx, &a, Some(&a)).await.expect_err("self");
    assert!(parent_error(&error).contains("own parent"), "{error}");
    let error = move_under(ctx, &a, Some(&c)).await.expect_err("cycle");
    assert!(parent_error(&error).contains("own ancestor"), "{error}");
    // Nothing changed.
    assert!(
        ctx.entities
            .get_raw(a.id)
            .await
            .expect("a")
            .fields
            .get(PARENT_FIELD)
            .is_none()
    );
    // A parent of another term set is refused by the reference's own settings.
    terms::create_set(
        ctx,
        &Actor::testing_operator(),
        name("regions"),
        "Regions",
        "",
    )
    .await
    .expect("second set");
    let mut data = EntityData::new("Elsewhere").published(true);
    data.fields
        .insert(PARENT_FIELD.to_owned(), json!(a.id.to_string()));
    assert!(
        ctx.entities
            .create(
                NewEntity::new(name("term"), name("regions"), data),
                RevisionMeta::default()
            )
            .await
            .is_err()
    );
    // Depth: a chain of MAX_DEPTH levels takes no more below its deepest term.
    let mut chain = vec![c.clone()];
    while chain.len() < MAX_DEPTH - 2 {
        let last = chain.last().cloned().expect("a term");
        chain.push(term(ctx, &format!("L{}", chain.len()), Some(&last)).await);
    }
    let deepest = chain.last().cloned().expect("a term");
    assert!(
        ctx.entities
            .create(
                NewEntity::new(name("term"), name("topics"), {
                    let mut data = EntityData::new("Too deep").published(true);
                    data.fields
                        .insert(PARENT_FIELD.to_owned(), json!(deepest.id.to_string()));
                    data
                }),
                RevisionMeta::default(),
            )
            .await
            .is_err()
    );
    // …and a subtree cannot be moved where it would go deeper.
    let sibling = term(ctx, "Sibling", None).await;
    let child = term(ctx, "Child", Some(&sibling)).await;
    let error = move_under(ctx, &sibling, Some(&deepest))
        .await
        .expect_err("too deep");
    assert!(parent_error(&error).contains("deeper"), "{error}");
    assert!(move_under(ctx, &child, Some(&a)).await.is_ok());
}

#[corlith_db::test]
async fn whole_tree_saves_are_checked_first_and_need_edit_access(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    let a = term(ctx, "A", None).await;
    let b = term(ctx, "B", None).await;
    let c = term(ctx, "C", Some(&b)).await;
    let admin = principal(ctx, Some(&user(ctx, "root", &["administrator"]).await)).await;
    let entry = |term: &Entity, parent: Option<&Entity>, position: i64| TreeEntry {
        id: term.id,
        parent: parent.map(|p| p.id),
        position,
    };
    // A submitted cycle (A under C, B under A, C under B) is refused before anything moves.
    let cycle = [
        entry(&a, Some(&c), 0),
        entry(&b, Some(&a), 0),
        entry(&c, Some(&b), 0),
    ];
    let error = terms::save_tree(ctx, &admin, &name("topics"), &cycle)
        .await
        .expect_err("cycle");
    assert!(error.to_string().contains("ancestor"), "{error}");
    assert!(
        ctx.entities
            .get_raw(a.id)
            .await
            .expect("a")
            .fields
            .get(PARENT_FIELD)
            .is_none()
    );
    // A term of no set, twice, or a stranger: refused.
    for wrong in [
        vec![entry(&a, None, 0), entry(&a, None, 1)],
        vec![TreeEntry {
            id: Uuid::now_v7(),
            parent: None,
            position: 0,
        }],
        vec![TreeEntry {
            id: a.id,
            parent: Some(Uuid::now_v7()),
            position: 0,
        }],
    ] {
        assert!(
            terms::save_tree(ctx, &admin, &name("topics"), &wrong)
                .await
                .is_err()
        );
    }
    // A swap that passes through what would be a cycle midway (B under C, C to the top) is
    // judged against the planned tree, so it succeeds.
    let swap = [
        entry(&c, None, 0),
        entry(&b, Some(&c), 0),
        entry(&a, Some(&c), 1),
    ];
    let moved = terms::save_tree(ctx, &admin, &name("topics"), &swap)
        .await
        .expect("saved");
    assert_eq!(moved, 3);
    let tree = terms::tree(ctx, &admin, &name("topics"))
        .await
        .expect("tree");
    assert_eq!(tree.len(), 1);
    assert_eq!(tree[0].title, "C");
    let children: Vec<&str> = tree[0].children.iter().map(|n| n.title.as_str()).collect();
    assert_eq!(children, ["B", "A"]);
    // Someone who may not edit terms cannot rearrange them.
    role(
        ctx,
        "viewer",
        &["term.view_published", "term.view_unpublished"],
    )
    .await;
    let viewer = principal(ctx, Some(&user(ctx, "vic", &["viewer"]).await)).await;
    let error = terms::save_tree(ctx, &viewer, &name("topics"), &[entry(&a, None, 0)])
        .await
        .expect_err("no edit access");
    assert!(
        matches!(error, Error::AccessDenied(_) | Error::Validation(_)),
        "{error}"
    );
}

#[corlith_db::test]
async fn deleting_a_parent_moves_its_children_up_and_referenced_terms_follow_their_field(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    let parent = term(ctx, "Parent", None).await;
    let child = term(ctx, "Child", Some(&parent)).await;
    // Content that references the parent with the default policy keeps it from being deleted.
    let articles = Subtype::new(name("content"), name("story"), "Story").with_field(
        FieldDefinition::new(name("topic"), "Topic", name("entity_reference"))
            .settings(json!({ "target_type": "term", "target_subtypes": ["topics"] })),
    );
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), articles)
        .await
        .expect("subtype");
    let mut data = EntityData::new("Story").published(true);
    data.fields
        .insert("topic".to_owned(), json!(parent.id.to_string()));
    let story = ctx
        .entities
        .create(
            NewEntity::new(name("content"), name("story"), data),
            RevisionMeta::default(),
        )
        .await
        .expect("story");
    assert!(matches!(
        ctx.entities.delete(parent.id).await,
        Err(Error::Conflict(_))
    ));
    ctx.entities.delete(story.id).await.expect("story deleted");
    ctx.entities
        .delete(parent.id)
        .await
        .expect("parent deleted");
    let kept = ctx.entities.get_raw(child.id).await.expect("child kept");
    assert!(
        kept.fields.get(PARENT_FIELD).is_none(),
        "moved to the top level"
    );
}

fn autocomplete_offer(create_new: bool) -> FormOffer {
    FormOffer::new(vec![EffectiveComponent {
        field: name("topic"),
        input: name("term_autocomplete"),
        settings: json!({ "create_new": create_new }),
        required: false,
        label: "Topic".into(),
        help: String::new(),
        section: None,
    }])
}

/// A typed name finds the term of that name even when more terms than one page of a query
/// holds contain its words, so no second term of the name is made.
#[corlith_db::test]
async fn a_typed_name_finds_its_term_among_many_that_contain_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    let existing = term(ctx, "Rust", None).await;
    for n in 0..=corlith_entity::MAX_LIMIT {
        term(ctx, &format!("Rust {n}"), None).await;
    }
    let stories = Subtype::new(name("content"), name("story"), "Story").with_field(
        FieldDefinition::new(name("topic"), "Topic", name("entity_reference"))
            .settings(json!({ "target_type": "term", "target_subtypes": ["topics"] })),
    );
    let stories = ctx
        .entity_access
        .create_subtype(&Actor::testing_operator(), stories)
        .await
        .expect("subtype");
    role(
        ctx,
        "curator",
        &["term.view_published", "term.topics.create"],
    )
    .await;
    let curator = principal(ctx, Some(&user(ctx, "cat", &["curator"]).await)).await;
    let Value::Object(fields) = json!({ "topic": { "new": "rust" } }) else {
        panic!("object")
    };
    let saved = create_typed_terms(ctx, &curator, &stories, &autocomplete_offer(true), fields)
        .await
        .expect("found");
    assert_eq!(saved["topic"], json!(existing.id.to_string()));
}

#[corlith_db::test]
async fn typed_new_terms_need_the_sets_create_permission(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    let existing = term(ctx, "Rust", None).await;
    let stories = Subtype::new(name("content"), name("story"), "Story").with_field(
        FieldDefinition::new(name("topic"), "Topic", name("entity_reference"))
            .cardinality(corlith_entity::Cardinality::Unlimited)
            .settings(json!({ "target_type": "term", "target_subtypes": ["topics"] })),
    );
    let stories = ctx
        .entity_access
        .create_subtype(&Actor::testing_operator(), stories)
        .await
        .expect("subtype");
    role(
        ctx,
        "writer",
        &["term.view_published", "content.story.create"],
    )
    .await;
    role(
        ctx,
        "curator",
        &[
            "term.view_published",
            "term.topics.create",
            "content.story.create",
        ],
    )
    .await;
    let writer = principal(ctx, Some(&user(ctx, "wes", &["writer"]).await)).await;
    let curator = principal(ctx, Some(&user(ctx, "cat", &["curator"]).await)).await;
    let fields = |value: Value| {
        let Value::Object(map) = json!({ "topic": value }) else {
            panic!("object")
        };
        map
    };
    // Without the permission: refused; with create_new off: refused for everyone.
    let error = create_typed_terms(
        ctx,
        &writer,
        &stories,
        &autocomplete_offer(true),
        fields(json!([{ "new": "Gardening" }])),
    )
    .await
    .expect_err("no permission");
    assert!(error.to_string().contains("may not add terms"), "{error}");
    assert!(
        create_typed_terms(
            ctx,
            &curator,
            &stories,
            &autocomplete_offer(false),
            fields(json!([{ "new": "Gardening" }]))
        )
        .await
        .is_err()
    );
    // With it: an existing name (any case) is reused, a new one is created, published.
    let saved = create_typed_terms(
        ctx,
        &curator,
        &stories,
        &autocomplete_offer(true),
        fields(json!([{ "new": "rust" }, { "new": "Gardening" }])),
    )
    .await
    .expect("created");
    let ids = saved["topic"].as_array().expect("list");
    assert_eq!(ids[0], json!(existing.id.to_string()));
    let created = ctx
        .entities
        .get_raw(Uuid::parse_str(ids[1].as_str().expect("id")).expect("uuid"))
        .await
        .expect("new term");
    assert_eq!(
        (created.title.as_str(), created.status),
        ("Gardening", true)
    );
    // A typed name with hidden characters is refused; so are too many at once.
    assert!(
        create_typed_terms(
            ctx,
            &curator,
            &stories,
            &autocomplete_offer(true),
            fields(json!([{ "new": "x\u{202E}y" }]))
        )
        .await
        .is_err()
    );
    let many: Vec<Value> = (0..=terms::MAX_NEW_TERMS)
        .map(|n| json!({ "new": format!("New {n}") }))
        .collect();
    assert!(
        create_typed_terms(
            ctx,
            &curator,
            &stories,
            &autocomplete_offer(true),
            fields(Value::Array(many))
        )
        .await
        .is_err()
    );
    // A typed name outside a term input stays as it is (the field type refuses it on save).
    let untouched = create_typed_terms(
        ctx,
        &curator,
        &stories,
        &FormOffer::new(Vec::new()),
        fields(json!([{ "new": "Sneaky" }])),
    )
    .await
    .expect("left alone");
    assert_eq!(untouched["topic"], json!([{ "new": "Sneaky" }]));
    let mut data = EntityData::new("S");
    data.fields = untouched;
    assert!(
        ctx.entities
            .create(
                NewEntity::new(name("content"), name("story"), data),
                RevisionMeta::default()
            )
            .await
            .is_err()
    );
}

#[corlith_db::test]
async fn term_pages_list_and_count_only_what_the_visitor_may_view(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    topics(ctx).await;
    let topic = term(ctx, "Rust", None).await;
    let stories = Subtype::new(name("content"), name("story"), "Story").with_field(
        FieldDefinition::new(name("topic"), "Topic", name("entity_reference"))
            .cardinality(corlith_entity::Cardinality::Unlimited)
            .settings(json!({ "target_type": "term", "target_subtypes": ["topics"] })),
    );
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), stories)
        .await
        .expect("subtype");
    for (title, published) in [("One", true), ("Two", true), ("Secret draft", false)] {
        let mut data = EntityData::new(title).published(published);
        data.fields
            .insert("topic".to_owned(), json!([topic.id.to_string()]));
        ctx.entities
            .create(
                NewEntity::new(name("content"), name("story"), data),
                RevisionMeta::default(),
            )
            .await
            .expect("story");
    }
    // An unrelated published story is not listed.
    ctx.entities
        .create(
            NewEntity::new(
                name("content"),
                name("story"),
                EntityData::new("Other").published(true),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("story");
    let anonymous = principal(ctx, None).await;
    let page = ctx
        .entity_access
        .query(
            &anonymous,
            terms::items_query(ctx, &name("topics"), topic.id)
                .await
                .expect("query"),
        )
        .await
        .expect("listed");
    let titles: Vec<&str> = page.items.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(page.total, 2, "{titles:?}");
    assert!(!titles.contains(&"Secret draft") && !titles.contains(&"Other"));
    // An editor who may see drafts still only gets published items on the term page.
    let admin = principal(ctx, Some(&user(ctx, "root", &["administrator"]).await)).await;
    let page = ctx
        .entity_access
        .query(
            &admin,
            terms::items_query(ctx, &name("topics"), topic.id)
                .await
                .expect("query"),
        )
        .await
        .expect("listed");
    assert_eq!(page.total, 2);
    // The term itself, when unpublished, is not viewable by visitors.
    let hidden_term = ctx
        .entity_access
        .create(
            &admin,
            name("term"),
            name("topics"),
            EntityEdit {
                title: "Hidden".into(),
                published: false,
                fields: serde_json::Map::new(),
            },
        )
        .await
        .expect("term");
    assert!(
        !terms::may_view(ctx, &anonymous, hidden_term.id)
            .await
            .expect("decided")
    );
    assert!(
        terms::may_view(ctx, &admin, hidden_term.id)
            .await
            .expect("decided")
    );
}
