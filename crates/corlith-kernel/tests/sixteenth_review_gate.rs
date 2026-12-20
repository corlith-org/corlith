//! Exploit tests for the sixteenth security review's G8, on every backend: the authority
//! gate's decisions about permissions derived from configuration (stage moves, translate
//! permissions) when the instance deciding has not declared them (another instance created
//! them). Two instances share one database.

use std::collections::BTreeMap;

use corlith_auth::{NewRole, NewUser, User};
use corlith_core::{Error, Identifier};
use corlith_db::Db;
use corlith_entity::{FieldDefinition, Subtype};
use corlith_kernel::governance::{self, Actor, REVOKE_NOT_HELD};
use corlith_kernel::language::{Language, LanguageSettings};
use corlith_kernel::stages::{self, StageSet};
use corlith_kernel::{App, AppBuilder, AppContext};
use serde_json::json;

const PASSWORD: &str = "correct horse battery staple";

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

async fn instance(db: &Db) -> App {
    AppBuilder::testing(db.clone())
        .build()
        .await
        .expect("builds")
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

fn news() -> StageSet {
    serde_json::from_value(json!({
        "name": "news",
        "label": "News",
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "published", "label": "Published", "live": true }
        ],
        "start": "draft",
        "moves": [
            { "name": "publish", "label": "Publish", "from": ["draft"], "to": "published" }
        ],
        "subtypes": ["report"]
    }))
    .expect("set")
}

fn refused_as_not_held(result: &Result<(), Error>) -> bool {
    matches!(result, Err(Error::Validation(errors))
    if errors.iter().any(|(_, messages)| {
        messages.iter().any(|message| message.contains(REVOKE_NOT_HELD))
    }))
}

/// Instances A and B on `db`, B started first; on A, the `report` type in set `news` with move
/// `publish` granted to `reviewer`; a limited role administrator `rolf` (only
/// `role.administer`).
async fn moves_made_on_a(db: &Db) -> (App, App, User) {
    let b = instance(db).await;
    let a = instance(db).await;
    let ctx = a.context();
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("report"), "Report")
                .with_field(FieldDefinition::new(name("body"), "Body", name("text"))),
        )
        .await
        .expect("subtype");
    stages::config::save(ctx, &Actor::testing_operator(), news(), true)
        .await
        .expect("set");
    role(ctx, "reviewer", &[]).await;
    governance::grant(
        ctx,
        &Actor::testing_operator(),
        "reviewer",
        "stage_move.news.publish",
        false,
    )
    .await
    .expect("granted on A");
    role(ctx, "role_admins", &["admin.access", "role.administer"]).await;
    let rolf = user(ctx, "rolf", &["role_admins"]).await;
    (a, b, rolf)
}

/// G8: on an instance that had not declared a move another instance created, a limited role
/// administrator revoked the move's grants it does not hold (the undeclared permission was
/// skipped as "conferring nothing"): it took away what it could not give.
#[corlith_db::test]
async fn attack_a_limited_actor_cannot_revoke_a_move_declared_elsewhere(db: Db) {
    let (a, b, rolf) = moves_made_on_a(&db).await;
    assert!(
        b.context()
            .permissions
            .get("stage_move.news.publish")
            .is_none(),
        "B has not declared the move"
    );
    let revoked = governance::save_grants(
        b.context(),
        &Actor::unattended(rolf.id),
        BTreeMap::from([("reviewer".to_owned(), Vec::new())]),
        false,
        &[],
    )
    .await;
    assert!(refused_as_not_held(&revoked), "{revoked:?}");
    let grants = a
        .context()
        .roles
        .permissions_of("reviewer")
        .await
        .expect("grants");
    assert!(
        grants
            .iter()
            .any(|grant| grant == "stage_move.news.publish"),
        "{grants:?}"
    );
}

/// G8 (availability, failing closed): a move created elsewhere is refused to a grant here
/// until this instance declares it; nothing is granted.
#[corlith_db::test]
async fn a_move_created_elsewhere_is_refused_here_until_declared(db: Db) {
    let (a, b, _) = moves_made_on_a(&db).await;
    role(a.context(), "editors", &[]).await;
    let refused = governance::grant(
        b.context(),
        &Actor::testing_operator(),
        "editors",
        "stage_move.news.publish",
        false,
    )
    .await;
    assert!(matches!(refused, Err(Error::Validation(_))), "{refused:?}");
    assert!(
        !a.context()
            .roles
            .permissions_of("editors")
            .await
            .expect("grants")
            .iter()
            .any(|grant| grant == "stage_move.news.publish")
    );
    // Once B reads the sets, the move is declared there and may be granted.
    b.context().stages.sets().await.expect("sets");
    governance::grant(
        b.context(),
        &Actor::testing_operator(),
        "editors",
        "stage_move.news.publish",
        false,
    )
    .await
    .expect("granted once declared");
}

/// G8, the same for a language's translate permission declared on another instance.
#[corlith_db::test]
async fn attack_a_limited_actor_cannot_revoke_a_translate_permission_declared_elsewhere(db: Db) {
    let b = instance(&db).await;
    let a = instance(&db).await;
    let ctx = a.context();
    let mut settings = LanguageSettings::default();
    settings.languages.push(Language {
        code: "fr".to_owned(),
        name: "French".to_owned(),
        direction: corlith_kernel::language::Direction::Ltr,
        enabled: true,
        prefix: Some("fr".to_owned()),
        domain: None,
    });
    corlith_kernel::language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("languages");
    ctx.languages.settings().await.expect("declared on A");
    let permission = corlith_kernel::access::translate_permission("fr");
    role(ctx, "translators", &[]).await;
    governance::grant(
        ctx,
        &Actor::testing_operator(),
        "translators",
        &permission,
        false,
    )
    .await
    .expect("granted on A");
    role(ctx, "role_admins", &["admin.access", "role.administer"]).await;
    let rolf = user(ctx, "rolf", &["role_admins"]).await;
    assert!(b.context().permissions.get(&permission).is_none());
    let revoked = governance::save_grants(
        b.context(),
        &Actor::unattended(rolf.id),
        BTreeMap::from([("translators".to_owned(), Vec::new())]),
        false,
        &[],
    )
    .await;
    assert!(refused_as_not_held(&revoked), "{revoked:?}");
    assert!(
        ctx.roles
            .permissions_of("translators")
            .await
            .expect("grants")
            .contains(&permission)
    );
}
