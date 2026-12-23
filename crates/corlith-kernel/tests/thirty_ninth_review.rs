//! The thirty-ninth and fortieth reviews' findings at the authority gate: the password proof is
//! bound to its account and its moment and used once (AF4).

use corlith_auth::{NewUser, User};
use corlith_core::Error;
use corlith_db::Db;
use corlith_kernel::config_transfer::{self, Documents};
use corlith_kernel::governance::{self, Actor, Authority, Bearer, Origin, STEP_UP_FIELD, Source};
use corlith_kernel::step_up::{self, StepUp};
use corlith_kernel::{App, AppBuilder, AppContext};
use serde_json::json;

const PASSWORD: &str = "correct horse battery staple";

async fn app(db: Db) -> App {
    AppBuilder::testing(db).build().await.expect("builds")
}

async fn account(ctx: &AppContext, username: &str, roles: &[&str]) -> User {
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

fn refused_with(result: &Result<impl std::fmt::Debug, Error>, field: &str) -> bool {
    matches!(result, Err(Error::Validation(errors)) if !errors.get(field).is_empty())
}

/// Every document the operator exports, with `system.site` named `name`.
async fn documents_with_site(ctx: &AppContext, name: &str) -> Documents {
    let mut documents = config_transfer::export_documents_within(ctx, &Authority::Full, true)
        .await
        .expect("exported");
    documents.insert(
        "system.site".to_owned(),
        json!({ "name": name, "front_page_subtype": "" }),
    );
    Documents::from_values(documents).expect("documents")
}

fn session(user: &User) -> Actor {
    Actor::user(user.id).from_origin(
        Origin::testing(Bearer::Session, false).with_session("0123456789abcdef".to_owned()),
    )
}

async fn proof_of(ctx: &AppContext, user: &User) -> step_up::PasswordConfirmed {
    match step_up::confirm_password(ctx, user.id, PASSWORD)
        .await
        .expect("confirmed")
    {
        StepUp::Confirmed(proof) => proof,
        other => panic!("the password is right: {other:?}"),
    }
}

/// AF4 (exploit): the proof that a password was confirmed named no account, so a session of one
/// account (a stolen administrator's session) passed the import's second factor with the
/// password of another (the thief's own). Now the proof names its account and is refused for
/// any other.
#[corlith_db::test]
async fn af4_a_password_proof_is_refused_for_another_account(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let thief = account(ctx, "thief", &[]).await;
    let stored = ctx.config.list("").await.expect("config");
    let proof = proof_of(ctx, &thief).await;
    let given = session(&root).via(Source::Import).with_password(proof);
    assert!(refused_with(&given, STEP_UP_FIELD), "{given:?}");
    // Without it, the stolen session imports nothing either.
    let actor = session(&root).via(Source::Import);
    let previewed =
        governance::preview_import(ctx, &actor, documents_with_site(ctx, "Taken over").await).await;
    assert!(refused_with(&previewed, STEP_UP_FIELD), "{previewed:?}");
    let imported = governance::import_config(
        ctx,
        &actor,
        documents_with_site(ctx, "Taken over").await,
        false,
    )
    .await;
    assert!(refused_with(&imported, STEP_UP_FIELD), "{imported:?}");
    assert_eq!(ctx.config.list("").await.expect("config"), stored);
}

/// AF4 (exploit): the proof was `Copy` and named no moment: one confirmation could be kept and
/// shown to the gate for every later change. A proof is now used up by the gate that accepts it,
/// and good only within `step_up::PROOF_LIFETIME` of its making on the kernel's clock.
#[corlith_db::test]
async fn af4_a_password_proof_is_used_once_and_expires(db: Db) {
    let clock = corlith_cache::ManualClock::fixed();
    let app = AppBuilder::testing(db)
        .clock(clock.clone())
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let given = || async {
        session(&root)
            .via(Source::Import)
            .with_password(proof_of(ctx, &root).await)
            .expect("its own account's proof")
    };
    // Used once: the preview takes it, the import after it with the same actor is refused.
    let actor = given().await;
    governance::preview_import(ctx, &actor, documents_with_site(ctx, "Once").await)
        .await
        .expect("a fresh proof");
    let again =
        governance::preview_import(ctx, &actor, documents_with_site(ctx, "Twice").await).await;
    assert!(refused_with(&again, STEP_UP_FIELD), "{again:?}");
    let copied = actor.clone();
    let imported =
        governance::import_config(ctx, &copied, documents_with_site(ctx, "Twice").await, false)
            .await;
    assert!(
        refused_with(&imported, STEP_UP_FIELD),
        "a copy: {imported:?}"
    );
    // Kept past its lifetime, it is refused.
    let actor = given().await;
    clock.advance(step_up::PROOF_LIFETIME + std::time::Duration::from_secs(1));
    let late =
        governance::preview_import(ctx, &actor, documents_with_site(ctx, "Late").await).await;
    assert!(refused_with(&late, STEP_UP_FIELD), "{late:?}");
    // Within it, it is accepted.
    let actor = given().await;
    clock.advance(step_up::PROOF_LIFETIME - std::time::Duration::from_secs(1));
    governance::import_config(
        ctx,
        &actor,
        documents_with_site(ctx, "In time").await,
        false,
    )
    .await
    .expect("within its lifetime");
}

// ---------------------------------------------------------------------------------------
// AF7: a narrowed actor is not its account, rule by rule
// ---------------------------------------------------------------------------------------

fn scope(permissions: &[&str]) -> std::collections::BTreeSet<String> {
    permissions.iter().map(|p| (*p).to_owned()).collect()
}

/// Account `owner` as a token scoped to `permissions` acts the day it passes the step-up: its
/// authority narrowed to the scope, no one present.
fn narrowed(owner: &User, permissions: &[&str]) -> Actor {
    Actor::unattended(owner.id).within(&scope(permissions))
}

/// A role `name` granting `permissions`.
async fn role(ctx: &AppContext, name: &str, permissions: &[&str]) {
    governance::create_role(
        ctx,
        &Actor::testing_operator(),
        corlith_auth::NewRole {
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

/// Whether `result` was refused with `message` on `field`.
fn refused_saying(
    result: &Result<impl std::fmt::Debug, Error>,
    field: &str,
    message: &corlith_core::Message,
) -> bool {
    matches!(result, Err(Error::Validation(errors))
        if errors.get(field).iter().any(|text| text.as_message() == Some(message)))
}

/// AF7 (exploit, the enrolment-credentials rule alone): an account that must still set up
/// two-step sign-in has its address and password guarded — whoever changes them could enrol in
/// its place. A narrowed actor of that very account, whose scope covers the account's roles (so
/// the takeover rule lets it through), was exempt as "the account itself". It is refused now on
/// this rule, which nothing else refuses; the account's own unnarrowed actor still may.
#[corlith_db::test]
async fn af7_a_narrowed_actor_is_held_to_the_enrolment_credentials_rule(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    // The account administers accounts through the implicit role every signed-in account
    // holds, and its own role confers nothing restricted: the takeover rule lets its narrowed
    // actor change it, so only the enrolment rule is left to refuse.
    role(ctx, "staff", &["admin.access", "content.view_published"]).await;
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            "authenticated",
            ["user.administer"],
        )
        .await
        .expect("grants");
    let permissions = ["admin.access", "user.administer", "content.view_published"];
    governance::update_role_with(
        ctx,
        &Actor::testing_operator(),
        "staff",
        corlith_auth::RoleUpdate::default(),
        Some(true),
    )
    .await
    .expect("marked for two-step sign-in");
    let sam = account(ctx, "sam", &["staff"]).await;
    assert!(ctx.users.two_step_required(sam.id).await.expect("read"));
    let change = |email: &str| governance::UserChange {
        username: "sam".into(),
        email: email.into(),
        status: corlith_auth::UserStatus::Active,
        roles: vec!["staff".into()],
        password: None,
    };
    let refused = governance::update_user(
        ctx,
        &narrowed(&sam, &permissions),
        sam.id,
        change("elsewhere@example.com"),
        &[],
    )
    .await;
    assert!(
        refused_saying(&refused, "email", &governance::enrolment_credentials()),
        "the enrolment rule: {refused:?}"
    );
    assert_eq!(
        ctx.users.get(sam.id).await.expect("read").email,
        "sam@example.com"
    );
    governance::update_user(
        ctx,
        &Actor::unattended(sam.id),
        sam.id,
        change("sam.new@example.com"),
        &[],
    )
    .await
    .expect("the account itself");
}

/// AF7 (exploit, the revocation rule alone): a narrowed actor may give up the very token it
/// acts with, and nothing else of its owner's: revoking a sibling token was let through as "its
/// own account's". It is answered as a token it may not see now.
#[corlith_db::test]
async fn af7_a_narrowed_actor_revokes_no_sibling_token(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let mint = |name: &str| governance::api_tokens::NewToken {
        owner: root.id,
        name: name.to_owned(),
        scopes: Some(vec!["api.tokens.own".to_owned()]),
        expires_in_days: None,
    };
    let operator = Actor::testing_operator();
    let acting = governance::api_tokens::create(ctx, &operator, mint("acting"))
        .await
        .expect("token");
    let sibling = governance::api_tokens::create(ctx, &operator, mint("sibling"))
        .await
        .expect("token");
    let actor = narrowed(&root, &["api.tokens.own"])
        .from_origin(Origin::testing(Bearer::Token, false).with_token(acting.record.id));
    let refused = governance::api_tokens::revoke(ctx, &actor, sibling.record.id).await;
    assert!(matches!(refused, Err(Error::NotFound(_))), "{refused:?}");
    let (tokens, _) = governance::api_tokens::list(ctx, Some(root.id), 0, 10)
        .await
        .expect("list");
    assert!(
        tokens
            .iter()
            .all(|token| token.id != sibling.record.id || token.revoked_at.is_none()),
        "the sibling is still active"
    );
    governance::api_tokens::revoke(ctx, &actor, acting.record.id)
        .await
        .expect("its own token");
}

/// AF7 (the self-demotion rule of an account change alone): an administrator's narrowed actor
/// that removes its own administrator role is refused because it would demote itself — asked of
/// the account, not of the narrowed authority, which the limited-actor rules refuse as well.
#[corlith_db::test]
async fn af7_a_narrowed_administrator_is_refused_its_own_demotion_as_such(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let refused = governance::update_user(
        ctx,
        &narrowed(&root, &["admin.access", "user.administer"]),
        root.id,
        governance::UserChange {
            username: "root".into(),
            email: "root@example.com".into(),
            status: corlith_auth::UserStatus::Active,
            roles: Vec::new(),
            password: None,
        },
        &[],
    )
    .await;
    assert!(
        refused_saying(&refused, "roles", &governance::self_demote()),
        "refused as a self-demotion: {refused:?}"
    );
    assert_eq!(
        ctx.users.roles_of(root.id).await.expect("roles"),
        ["administrator"]
    );
}

/// AF7 (the self-demotion rule of a role deletion alone): an administrator's narrowed actor that
/// deletes the administrator role it holds is refused because it would demote itself, before the
/// rule that a limited actor deletes no administrator role.
#[corlith_db::test]
async fn af7_a_narrowed_administrator_deleting_its_role_is_refused_as_a_demotion(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    account(ctx, "root", &["administrator"]).await;
    governance::create_role(
        ctx,
        &Actor::testing_operator(),
        corlith_auth::NewRole {
            name: "chiefs".to_owned(),
            label: "Chiefs".to_owned(),
            position: 0,
            is_admin: true,
        },
    )
    .await
    .expect("an administrator role");
    let chief = account(ctx, "chief", &["chiefs"]).await;
    let refused = governance::delete_role(
        ctx,
        &narrowed(&chief, &["admin.access", "role.administer"]),
        "chiefs",
        &[],
    )
    .await;
    let own = corlith_core::Text::from(governance::self_demote()).current();
    assert!(
        matches!(&refused, Err(Error::Conflict(message)) if *message == own),
        "refused as a self-demotion: {refused:?}"
    );
    assert!(ctx.roles.get("chiefs").await.is_ok());
}

/// AF7 (exploit): a token minted by a narrowed actor outlived the token that minted it: a leaked
/// token with `api.tokens.own` could make itself a successor before it was revoked. A token
/// minted by a narrowed actor now records its parent, expires no later than it, and is revoked
/// with it.
#[corlith_db::test]
async fn af7_a_token_minted_by_a_token_is_revoked_with_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let parent = governance::api_tokens::create(
        ctx,
        &Actor::testing_operator(),
        governance::api_tokens::NewToken {
            owner: root.id,
            name: "parent".to_owned(),
            scopes: Some(vec!["api.tokens.own".to_owned()]),
            expires_in_days: Some(7),
        },
    )
    .await
    .expect("parent");
    let actor = narrowed(&root, &["api.tokens.own"])
        .from_origin(Origin::testing(Bearer::Unattended, false).with_token(parent.record.id));
    let child = governance::api_tokens::create(
        ctx,
        &actor,
        governance::api_tokens::NewToken {
            owner: root.id,
            name: "child".to_owned(),
            scopes: Some(vec!["api.tokens.own".to_owned()]),
            expires_in_days: Some(365),
        },
    )
    .await
    .expect("child");
    assert!(
        child.record.expires_at <= parent.record.expires_at,
        "the child expires no later than its parent"
    );
    governance::api_tokens::revoke(ctx, &Actor::testing_operator(), parent.record.id)
        .await
        .expect("revoked");
    let (tokens, _) = governance::api_tokens::list(ctx, Some(root.id), 0, 10)
        .await
        .expect("list");
    let child = tokens
        .iter()
        .find(|token| token.id == child.record.id)
        .expect("the child");
    assert!(child.revoked_at.is_some(), "revoked with its parent");
}

/// AF7 (exploit): a narrowed actor's menu links were checked against everything its owner may
/// see: a token scoped to `menus.administer` alone learned, through the menu form's answer,
/// whether an item exists that its owner may view. Its links are now checked against what its
/// scope may view.
#[corlith_db::test]
async fn af7_a_narrowed_actors_menu_links_are_checked_against_its_scope(db: Db) {
    use corlith_core::Identifier;
    use corlith_entity::{FieldDefinition, Subtype};
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let name = |value: &str| Identifier::new(value).expect("identifier");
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
    let owner = ctx
        .access
        .principal_for(Some(root.id))
        .await
        .expect("principal");
    let item = ctx
        .entity_access
        .create(
            &owner,
            name("content"),
            name("memo"),
            corlith_kernel::EntityEdit {
                title: "Board minutes".to_owned(),
                published: false,
                fields: serde_json::Map::new(),
            },
        )
        .await
        .expect("an unpublished item");
    corlith_kernel::paths::create_menu(ctx, &Actor::testing_operator(), "nav", "Navigation")
        .await
        .expect("menu");
    let links = serde_json::from_value(json!([
        { "id": "secret", "title": "", "target": { "kind": "item", "id": item.id } }
    ]))
    .expect("links");
    let refused = corlith_kernel::paths::save_menu(
        ctx,
        &narrowed(&root, &["admin.access", "menus.administer"]),
        "nav",
        "Navigation",
        links,
    )
    .await;
    assert!(
        matches!(&refused, Err(Error::Validation(errors)) if !errors.get("links.secret").is_empty()),
        "{refused:?}"
    );
    let links = serde_json::from_value(json!([
        { "id": "secret", "title": "", "target": { "kind": "item", "id": item.id } }
    ]))
    .expect("links");
    corlith_kernel::paths::save_menu(ctx, &Actor::unattended(root.id), "nav", "Navigation", links)
        .await
        .expect("the owner may link what it may view");
}

/// AF7 (exploit): the password step-up spent its account's budget for a narrowed actor before
/// the two-step rules refused it: a token could lock its owner out of every step-up by failing
/// five times. A narrowed actor is refused before any password is checked now.
#[corlith_db::test]
async fn af7_a_narrowed_actor_spends_no_step_up_budget_of_its_owner(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let actor = narrowed(&root, &["user.administer"]);
    for _ in 0..step_up::MAX_FAILURES + 1 {
        let tried = governance::two_step::step_up(ctx, &actor, Some("a wrong guess"), None).await;
        assert!(tried.is_err(), "{tried:?}");
    }
    let started = governance::two_step::start(ctx, &actor, "a wrong guess", None).await;
    assert!(started.is_err());
    // The owner's budget is whole.
    governance::two_step::step_up(ctx, &Actor::unattended(root.id), Some(PASSWORD), None)
        .await
        .expect("the owner's step-up is not throttled");
}

// ---------------------------------------------------------------------------------------
// AF6: a dry run is read-only for locks and disk too
// ---------------------------------------------------------------------------------------

/// AF6 (exploit): an import's dry run took the authority gate's lock — which every change of
/// authority on the site waits for — and staged the documents, stored secrets included, in a
/// temporary directory while it compared. It now compares in memory from a read of the store:
/// it answers while another holds the gate, and reports what the import would do.
#[corlith_db::test]
async fn af6_a_dry_run_import_waits_for_no_gate(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let actor = Actor::unattended(root.id).via(Source::Import);
    let held = ctx
        .governance
        .lock()
        .await
        .expect("the gate held elsewhere");
    let previewed = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        governance::preview_import(ctx, &actor, documents_with_site(ctx, "Renamed").await),
    )
    .await;
    held.release().await.expect("released");
    let summary = previewed
        .expect("the dry run did not wait for the gate")
        .expect("a dry run");
    assert_eq!(summary.created, ["system.site"], "{summary:?}");
    assert!(summary.updated.is_empty() && summary.deleted.is_empty());
}
