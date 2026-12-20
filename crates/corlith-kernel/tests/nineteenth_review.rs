//! Exploit tests for the nineteenth security review, kernel side, on every backend. Each test
//! states an attack the review describes and asserts that it fails (docs/AGENTS.md rule 11).
//! The account-card findings (K3, K4, K5) are tested in `cards.rs`, the configuration
//! translation ones (K2) in `config_translation.rs`.

use std::collections::BTreeMap;

use corlith_auth::{NewRole, NewUser, User};
use corlith_core::{Error, ValidationErrors};
use corlith_db::Db;
use corlith_entity::overlay_document;
use corlith_kernel::config_transfer::Documents;
use corlith_kernel::governance::{self, Actor, Bearer, Origin, STEP_UP_FIELD};
use corlith_kernel::language::{self, Direction, Language, LanguageSettings};
use corlith_kernel::{App, AppBuilder, AppContext};
use serde_json::Value;

const PASSWORD: &str = "correct horse battery staple";

async fn app(db: Db) -> App {
    AppBuilder::testing(db).build().await.expect("builds")
}

async fn user(ctx: &AppContext, username: &str, permissions: &[&str]) -> User {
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
    user
}

/// `account`'s session, stepped up or not.
fn session(account: &User, stepped_up: bool) -> Actor {
    Actor::user(account.id).from_origin(Origin {
        session: Some("0123456789abcdef".to_owned()),
        bearer: Bearer::Session,
        stepped_up,
        ..Origin::default()
    })
}

fn refused_on(result: Result<impl std::fmt::Debug, Error>, field: &str) -> ValidationErrors {
    match result {
        Err(Error::Validation(errors)) if !errors.get(field).is_empty() => errors,
        other => panic!("expected a validation error on `{field}`, got {other:?}"),
    }
}

fn with(codes: &[&str]) -> LanguageSettings {
    let mut settings = LanguageSettings::default();
    for code in codes {
        settings.languages.push(Language {
            code: (*code).into(),
            name: (*code).into(),
            direction: Direction::Ltr,
            enabled: true,
            prefix: None,
            domain: None,
        });
    }
    settings
}

/// French and German configured, and a menu's label translated into French.
async fn translated_site(ctx: &AppContext) {
    language::save_settings(ctx, &Actor::testing_operator(), with(&["fr", "de"]))
        .await
        .expect("languages");
    corlith_kernel::paths::create_menu(ctx, &Actor::testing_operator(), "nav", "Navigation")
        .await
        .expect("menu");
    language::configuration::save(
        ctx,
        &Actor::testing_operator(),
        "fr",
        "menu.nav",
        BTreeMap::from([("label".to_owned(), "Navigation (fr)".to_owned())]),
    )
    .await
    .expect("translated");
}

async fn french_site_overlay(ctx: &AppContext) -> Option<Value> {
    ctx.config
        .get(&overlay_document("fr", "menu.nav"))
        .await
        .expect("reads")
}

/// K6. Exploit: a stolen session (or one mis-click) removes a language, and every configuration
/// translation of it is deleted for good. Removing a language that has translations needs the
/// session's step-up; removing one without, or adding one, does not.
#[corlith_db::test]
async fn k6_a_session_alone_cannot_delete_a_languages_translations(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    translated_site(ctx).await;
    let manager = user(ctx, "lena", &["languages.administer"]).await;
    refused_on(
        language::save_settings(ctx, &session(&manager, false), with(&["de"])).await,
        STEP_UP_FIELD,
    );
    assert!(
        french_site_overlay(ctx).await.is_some(),
        "the translations are kept"
    );
    // German has no translations: a session alone removes it, and adds another.
    language::save_settings(ctx, &session(&manager, false), with(&["fr"]))
        .await
        .expect("nothing irreversible");
    language::save_settings(ctx, &session(&manager, false), with(&["fr", "it"]))
        .await
        .expect("adding needs nothing");
    // After the step-up, French goes with its translations.
    language::save_settings(ctx, &session(&manager, true), with(&["it"]))
        .await
        .expect("stepped up");
    assert_eq!(french_site_overlay(ctx).await, None);
}

/// H11 (the import path). Exploit: a language removed by a configuration import kept its
/// translations (the importer did not administer them, so the import kept them), hidden until
/// the language was added again through the admin. The import deletes them with the language,
/// as the settings page does.
#[corlith_db::test]
async fn a_language_removed_by_an_import_takes_its_translations_with_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    translated_site(ctx).await;
    let importer = user(ctx, "ian", &["languages.administer"]).await;
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(
        dir.path()
            .join(format!("{}.yml", language::SETTINGS_DOCUMENT)),
        serde_yaml_ng::to_string(&with(&["de"])).expect("yaml"),
    )
    .expect("written");
    let documents = Documents::from_dir(dir.path()).expect("documents");
    governance::import_config(ctx, &Actor::unattended(importer.id), documents, false)
        .await
        .expect("imported");
    assert_eq!(french_site_overlay(ctx).await, None);
    language::save_settings(ctx, &Actor::testing_operator(), with(&["fr", "de"]))
        .await
        .expect("French again");
    assert_eq!(french_site_overlay(ctx).await, None);
}
