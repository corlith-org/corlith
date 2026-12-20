//! Translations of account cards, on every backend: a card shown in a language exactly as far as
//! the card is (its public state, audiences, consent and field access decided on the card), with
//! the translation's name and per-language values; translations written only by the card's
//! writers under the card's rules (no shared field, no rename by someone else), trimmed, gone
//! with the card, and never taken by the orphan sweep while their card lives. The adversarial
//! tests come first.

use corlith_auth::{NewRole, NewUser, Principal, User};
use corlith_core::{Error, Identifier};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::FieldDefinition;
use corlith_kernel::cards::{self, Audience, CardSettings, Pages};
use corlith_kernel::governance::{self, Actor, Origin};
use corlith_kernel::language::{self, Direction, Language, LanguageSettings, RequestLanguage};
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

/// The application with French, cards whose `biography` and `notes` are per-language, and
/// every account allowed to turn its card on.
async fn app(db: Db) -> App {
    let app = AppBuilder::testing(db).build().await.expect("builds");
    let ctx = app.context();
    governance::grant(
        ctx,
        &Actor::testing_operator(),
        corlith_auth::AUTHENTICATED_ROLE,
        cards::CARDS_PUBLISH_OWN,
        false,
    )
    .await
    .expect("grants");
    let mut languages = LanguageSettings::default();
    languages.languages.push(Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    language::save_settings(ctx, &Actor::testing_operator(), languages)
        .await
        .expect("languages");
    let mut subtype = cards::subtype(ctx).await.expect("subtype");
    for field in &mut subtype.fields {
        if field.name.as_str() == "biography" {
            field.per_language = true;
        }
    }
    subtype
        .fields
        .push(FieldDefinition::new(name("notes"), "Notes", name("text")).per_language(true));
    ctx.entity_access
        .update_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("per-language card fields");
    cards::save_settings(
        ctx,
        &Actor::testing_operator(),
        CardSettings {
            pages: Pages::Chosen,
            bylines: true,
            fields: [("biography".to_owned(), Audience::Public)].into(),
        },
    )
    .await
    .expect("settings");
    app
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

fn stepped_up(account: &User) -> Actor {
    Actor::unattended(account.id).from_origin(Origin {
        ip: None,
        session: Some("0123456789abcdef".to_owned()),
        stepped_up: true,
        bearer: governance::Bearer::Session,
        token: None,
    })
}

fn edit(title: &str, published: bool, fields: Value) -> EntityEdit {
    let Value::Object(fields) = fields else {
        panic!("fields are an object")
    };
    EntityEdit {
        title: title.to_owned(),
        published,
        fields,
    }
}

fn plain(text: &str) -> Value {
    json!({ "value": text, "format": "plain" })
}

/// `account`'s own card, public, with an English biography and private notes.
async fn own_card(ctx: &AppContext, account: &User) -> Uuid {
    let acting = principal(ctx, Some(account)).await;
    let agreed = cards::Consent::offered(
        &cards::settings(ctx).await.expect("settings"),
        &cards::subtype(ctx).await.expect("subtype"),
    );
    cards::save(
        ctx,
        &acting,
        &Actor::unattended(account.id),
        account.id,
        None,
        edit(
            "Ada L.",
            true,
            json!({ "biography": plain("Hello"), "notes": "private" }),
        ),
        Some(agreed),
    )
    .await
    .expect("saves own card")
    .id
}

/// `account`'s own French translation.
async fn own_french(ctx: &AppContext, account: &User, title: &str, fields: Value) -> Uuid {
    let acting = principal(ctx, Some(account)).await;
    let stored = match cards::card_of(ctx, account.id).await.expect("reads") {
        Some(card) => cards::translation_in(ctx, &card, "fr")
            .await
            .expect("reads")
            .map(|translation| translation.revision_id),
        None => None,
    };
    cards::save_translation(
        ctx,
        &acting,
        &Actor::unattended(account.id),
        account.id,
        "fr",
        stored,
        edit(title, false, fields),
    )
    .await
    .expect("saves its translation")
    .id
}

/// `work` in French, as a request whose language is French.
async fn in_french<F: std::future::Future>(ctx: &AppContext, work: F) -> F::Output {
    in_language(ctx, "fr", work).await
}

/// `work` as a request whose language is `code`.
async fn in_language<F: std::future::Future>(ctx: &AppContext, code: &str, work: F) -> F::Output {
    let settings = ctx.languages.settings().await.expect("languages");
    let chosen = settings.language(code).expect("configured").clone();
    let mut language = RequestLanguage::default_of(&settings);
    language.code = chosen.code;
    language.name = chosen.name;
    language::translation::within(language, work).await
}

fn names(seen: Option<&cards::Seen>) -> Vec<String> {
    let mut names: Vec<String> = seen
        .map(|seen| seen.card.fields.keys().cloned().collect())
        .unwrap_or_default();
    names.sort();
    names
}

// -- the adversarial tests ------------------------------------------------------------------

/// Exploit attempt: a translation shows a field wider than its card's consent and audiences,
/// or keeps a card public that is not. A card in a language is shown exactly as far as the card
/// is: the private notes stay private in French, a narrowed audience narrows every language, a
/// card turned off is shown in no language.
#[corlith_db::test]
async fn attack_a_translation_is_never_more_public_than_its_card(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = user(ctx, "ada", &[]).await;
    let id = own_card(ctx, &ada).await;
    own_french(
        ctx,
        &ada,
        "Ada (fr)",
        json!({ "biography": plain("Bonjour"), "notes": "privé" }),
    )
    .await;
    let anonymous = principal(ctx, None).await;
    let seen = in_french(ctx, cards::seen(ctx, &anonymous, id))
        .await
        .expect("reads")
        .expect("public");
    assert_eq!(seen.language, "fr");
    assert_eq!(seen.card.title, "Ada (fr)");
    assert_eq!(seen.card.id, id, "the card's identity");
    assert_eq!(names(Some(&seen)), ["biography"], "the notes stay private");
    assert_eq!(seen.card.fields["biography"]["value"], json!("Bonjour"));
    // The byline names the card in the page's language.
    let bylines = in_french(ctx, cards::bylines(ctx, &[ada.id]))
        .await
        .expect("bylines");
    assert_eq!(bylines[&ada.id].name, "Ada (fr)");
    // The account itself sees its notes in French too.
    let owner = principal(ctx, Some(&ada)).await;
    let mine = in_french(ctx, cards::seen(ctx, &owner, id))
        .await
        .expect("reads")
        .expect("own");
    assert_eq!(mine.card.fields["notes"], json!("privé"));
    // The site narrows the biography's audience: hidden in every language at once.
    cards::save_settings(
        ctx,
        &Actor::testing_operator(),
        CardSettings {
            pages: Pages::Chosen,
            bylines: true,
            fields: Default::default(),
        },
    )
    .await
    .expect("narrowed");
    let narrowed = in_french(ctx, cards::seen(ctx, &anonymous, id))
        .await
        .expect("reads");
    assert!(names(narrowed.as_ref()).is_empty(), "{narrowed:?}");
    // The card turned off: not shown in French either, and no byline.
    let stored = cards::card_of(ctx, ada.id)
        .await
        .expect("reads")
        .expect("card");
    cards::save(
        ctx,
        &owner,
        &Actor::unattended(ada.id),
        ada.id,
        Some(stored.revision_id),
        edit("Ada L.", false, json!({ "biography": plain("Hello") })),
        None,
    )
    .await
    .expect("turned off");
    assert!(
        in_french(ctx, cards::seen(ctx, &anonymous, id))
            .await
            .expect("reads")
            .is_none()
    );
    assert!(
        in_french(ctx, cards::bylines(ctx, &[ada.id]))
            .await
            .expect("bylines")
            .is_empty()
    );
}

/// A translation never carries a shared field (it is the card's in every language), and
/// someone else may change a translation's values under the gate but never rename it (only the
/// account renames its card); a translation's own row is no card page.
#[corlith_db::test]
async fn attack_translations_take_no_shared_field_and_no_rename_by_others(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = user(ctx, "ada", &[]).await;
    let id = own_card(ctx, &ada).await;
    let owner = principal(ctx, Some(&ada)).await;
    let refused = cards::save_translation(
        ctx,
        &owner,
        &Actor::unattended(ada.id),
        ada.id,
        "fr",
        None,
        edit(
            "Ada (fr)",
            false,
            json!({ "links": ["https://evil.example"] }),
        ),
    )
    .await;
    assert!(
        matches!(&refused, Err(Error::Validation(errors)) if !errors.get("fields.links").is_empty()),
        "{refused:?}"
    );
    let translation = own_french(ctx, &ada, "Ada (fr)", json!({ "notes": "privé" })).await;
    // A translation's id is not a card.
    let anonymous = principal(ctx, None).await;
    assert!(
        cards::seen(ctx, &anonymous, translation)
            .await
            .expect("reads")
            .is_none()
    );
    // A people administrator.
    ctx.roles
        .create(
            &corlith_auth::testing::authorized(),
            NewRole {
                name: "people".to_owned(),
                label: "people".to_owned(),
                position: 0,
                is_admin: false,
            },
        )
        .await
        .expect("role");
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            "people",
            ["user.administer", "user.view", "admin.access"],
        )
        .await
        .expect("grants");
    let manager = user(ctx, "manager", &["people"]).await;
    let acting = principal(ctx, Some(&manager)).await;
    let card = cards::card_of(ctx, ada.id)
        .await
        .expect("reads")
        .expect("card");
    let stored = cards::translation_in(ctx, &card, "fr")
        .await
        .expect("reads")
        .expect("translation");
    let renamed = cards::save_translation(
        ctx,
        &acting,
        &stepped_up(&manager),
        ada.id,
        "fr",
        Some(stored.revision_id),
        edit("Quelqu'un d'autre", false, json!({ "notes": "x" })),
    )
    .await;
    assert!(
        matches!(&renamed, Err(Error::Validation(errors)) if !errors.get("title").is_empty()),
        "{renamed:?}"
    );
    // From a session that did not step up, nothing at all.
    let session = Actor::unattended(manager.id).from_origin(Origin {
        ip: None,
        session: Some("0123456789abcdef".to_owned()),
        stepped_up: false,
        bearer: governance::Bearer::Session,
        token: None,
    });
    let unstepped = cards::save_translation(
        ctx,
        &acting,
        &session,
        ada.id,
        "fr",
        Some(stored.revision_id),
        edit("Ada (fr)", false, json!({ "notes": "x" })),
    )
    .await;
    assert!(unstepped.is_err(), "{unstepped:?}");
    // With it, the values (audited as a change of the card).
    cards::save_translation(
        ctx,
        &acting,
        &stepped_up(&manager),
        ada.id,
        "fr",
        Some(stored.revision_id),
        edit("Ada (fr)", false, json!({ "notes": "corrigé" })),
    )
    .await
    .expect("changed by the administrator");
    let card_now = ctx.entities.get_raw(id).await.expect("card");
    assert_eq!(card_now.title, "Ada L.", "the card itself is unchanged");
    assert!(card_now.status, "and still on");
}

/// A translation into the card's own language, a language the site does not have, or before the
/// card exists is refused.
#[corlith_db::test]
async fn a_translation_needs_a_card_and_another_language(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = user(ctx, "ada", &[]).await;
    let owner = principal(ctx, Some(&ada)).await;
    for code in ["fr", "en", "de"] {
        let refused = cards::save_translation(
            ctx,
            &owner,
            &Actor::unattended(ada.id),
            ada.id,
            code,
            None,
            edit("Ada", false, json!({})),
        )
        .await;
        assert!(
            matches!(refused, Err(Error::Validation(_))),
            "{code}: {refused:?}"
        );
        if code == "fr" {
            own_card(ctx, &ada).await;
        }
    }
}

/// A translation is trimmed like its card, goes with the card when the account is deleted (in
/// the card's own delete), and is never taken by the orphan sweep while its card lives.
#[corlith_db::test]
async fn translations_are_trimmed_swept_with_their_card_and_deleted_with_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = user(ctx, "ada", &[]).await;
    let id = own_card(ctx, &ada).await;
    let mut translation = Uuid::nil();
    for round in 0..(cards::KEPT_REVISIONS + 2) {
        translation = own_french(
            ctx,
            &ada,
            "Ada (fr)",
            json!({ "notes": format!("version {round}") }),
        )
        .await;
    }
    let revisions = ctx
        .entities
        .revisions(translation)
        .await
        .expect("revisions");
    assert!(
        revisions.len() <= cards::KEPT_REVISIONS,
        "{}",
        revisions.len()
    );
    // Made long ago: the sweep still leaves a linked card's translation.
    ctx.db
        .execute(
            &Query::update()
                .table("entities")
                .value(
                    "created_at",
                    corlith_db::Timestamp::from_datetime(
                        chrono::Utc::now() - chrono::TimeDelta::days(2),
                    )
                    .expect("time"),
                )
                .and_where(Expr::col("id").is_in([id, translation]))
                .to_owned(),
        )
        .await
        .expect("aged");
    assert_eq!(cards::sweep(ctx).await.expect("sweeps"), 0);
    assert!(ctx.entities.get_raw(translation).await.is_ok());
    // The account is deleted: its card and the card's translation go.
    governance::delete_user(ctx, &Actor::testing_operator(), ada.id)
        .await
        .expect("deleted");
    assert!(ctx.entities.get_raw(id).await.is_err());
    assert!(ctx.entities.get_raw(translation).await.is_err());
}

/// The account removes its translation; the card stays.
#[corlith_db::test]
async fn the_account_removes_its_translation(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = user(ctx, "ada", &[]).await;
    let id = own_card(ctx, &ada).await;
    let translation = own_french(ctx, &ada, "Ada (fr)", json!({})).await;
    let owner = principal(ctx, Some(&ada)).await;
    cards::delete_translation(ctx, &owner, &Actor::unattended(ada.id), ada.id, "fr")
        .await
        .expect("removed");
    assert!(ctx.entities.get_raw(translation).await.is_err());
    assert!(ctx.entities.get_raw(id).await.is_ok());
    let anonymous = principal(ctx, None).await;
    let seen = in_french(ctx, cards::seen(ctx, &anonymous, id))
        .await
        .expect("reads")
        .expect("public");
    assert_eq!(
        (seen.language.as_str(), seen.card.title.as_str()),
        ("en", "Ada L.")
    );
}

/// Twenty-first review M7: a card's fallback walk stops at the card's own language, as
/// content's does. With German falling back to English, then French, a card written in
/// English with a French translation is shown in English on a German page (as an item is),
/// never in French.
#[corlith_db::test]
async fn a_cards_fallback_stops_at_its_own_language(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let mut settings = ctx.languages.settings().await.expect("languages");
    settings.languages.push(Language {
        code: "de".into(),
        name: "Deutsch".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    settings
        .fallback
        .insert("de".into(), vec!["en".into(), "fr".into()]);
    language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("German");
    let ada = user(ctx, "ada", &[]).await;
    let id = own_card(ctx, &ada).await;
    own_french(
        ctx,
        &ada,
        "Ada (fr)",
        json!({ "biography": plain("Bonjour") }),
    )
    .await;
    let anonymous = principal(ctx, None).await;
    let german = in_language(ctx, "de", cards::seen(ctx, &anonymous, id))
        .await
        .expect("reads")
        .expect("public");
    assert_eq!(german.language, "en");
    assert_eq!(german.card.title, "Ada L.");
    let bylines = in_language(ctx, "de", cards::bylines(ctx, &[ada.id]))
        .await
        .expect("bylines");
    assert_eq!(bylines[&ada.id].name, "Ada L.");
    let french = in_french(ctx, cards::seen(ctx, &anonymous, id))
        .await
        .expect("reads")
        .expect("public");
    assert_eq!(french.language, "fr");
}
