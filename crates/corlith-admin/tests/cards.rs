//! Account cards through HTTP, on every backend. Exploit tests first (docs/AGENTS.md rule
//! 11): public pages and the web API never disclose an author's username or address; card
//! pages do not tell accounts apart and follow blocking at once (the page cache included); a
//! limited people administrator cannot rewrite a more privileged account's card, and a
//! session without its step-up changes nobody's.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::UserStatus;
use corlith_http::testing::TestClient;
use corlith_kernel::cards::{self, Audience, CardSettings, Pages};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::{App, AppContext, EntityEdit};
use serde_json::{Value, json};
use uuid::Uuid;

/// The username every test hides: it must never reach a public answer.
const LOGIN: &str = "zq_login_ada";

async fn api_app(db: corlith_db::Db) -> App {
    app_with(db, |builder| {
        builder.settings(|settings| settings.api.enabled = true)
    })
    .await
}

async fn settings(ctx: &AppContext, pages: Pages, bylines: bool, public: &[&str]) {
    cards::save_settings(
        ctx,
        &Actor::testing_operator(),
        CardSettings {
            pages,
            bylines,
            fields: public
                .iter()
                .map(|name| ((*name).to_owned(), Audience::Public))
                .collect(),
        },
    )
    .await
    .expect("card settings");
}

/// Every account may turn its own card on (granted to nobody on install).
async fn publishing(ctx: &AppContext) {
    governance::grant(
        ctx,
        &Actor::testing_operator(),
        corlith_auth::AUTHENTICATED_ROLE,
        cards::CARDS_PUBLISH_OWN,
        false,
    )
    .await
    .expect("grants");
}

/// The account's own card, saved in the kernel as the account, under the terms its form
/// shows now.
async fn card(ctx: &AppContext, account: &corlith_auth::User, published: bool) -> Uuid {
    let principal = ctx
        .access
        .principal_for(Some(account.id))
        .await
        .expect("principal");
    let revision = cards::card_of(ctx, account.id)
        .await
        .expect("reads")
        .map(|card| card.revision_id);
    let Value::Object(fields) = json!({
        "biography": { "value": "Writes compilers.", "format": "plain" },
        "links": ["https://example.org/ada"],
    }) else {
        unreachable!()
    };
    let agreed = cards::Consent::offered(
        &cards::settings(ctx).await.expect("settings"),
        &cards::subtype(ctx).await.expect("subtype"),
    );
    cards::save(
        ctx,
        &principal,
        &Actor::unattended(account.id),
        account.id,
        revision,
        EntityEdit {
            title: "Ada Lovelace".to_owned(),
            published,
            fields,
        },
        Some(agreed),
    )
    .await
    .expect("card saved")
    .id
}

async fn get(client: &mut TestClient, path: &str) -> (StatusCode, String) {
    let response = client.inertia_get(path).await;
    (response.status, response.text())
}

/// Exploit: today an item's page, the front page and the web API name its author by
/// username — the sign-in name, half of a credential — to anyone. With cards private (the
/// default) nothing names the author; with bylines on, the public card's display name does.
#[corlith_db::test]
async fn attack_public_pages_and_the_api_never_name_an_authors_username(db: corlith_db::Db) {
    let app = api_app(db).await;
    let ctx = app.context();
    publishing(ctx).await;
    let ada = user(ctx, LOGIN, &[]).await;
    let item = article(ctx, "Notes on engines", true, Some(&ada)).await;
    let mut visitor = visitor(&app).await;
    let item_path = format!("/content/{}", item.id);
    let api_path = format!("/api/v1/types/article/items/{}", item.id);
    for path in ["/", item_path.as_str(), api_path.as_str()] {
        let response = visitor.inertia_get(path).await;
        assert_eq!(response.status, StatusCode::OK, "{path}");
        let text = response.text();
        assert!(!text.contains(LOGIN), "{path} names the author's login");
        assert!(!text.contains("@example.com"), "{path} names an address");
    }
    let page = visitor.inertia_get(&item_path).await.page();
    assert_eq!(page.props["entity"]["owner"], Value::Null);
    // Bylines on, the account's card public: the display name, linked to its page.
    settings(ctx, Pages::Chosen, true, &[]).await;
    let card = card(ctx, &ada, true).await;
    let page = visitor.inertia_get(&item_path).await.page();
    assert_eq!(page.props["entity"]["owner"], "Ada Lovelace");
    assert_eq!(page.props["entity"]["owner_url"], cards::page_path(card));
    let api = visitor.get(&api_path).await;
    assert_eq!(api.json()["item"]["owner"], "Ada Lovelace");
    for text in [
        visitor.inertia_get(&item_path).await.text(),
        visitor.inertia_get("/").await.text(),
        api.text(),
    ] {
        assert!(!text.contains(LOGIN));
    }
}

/// Exploit: probing `/people/<id>` tells a private card, a blocked account's card, an item's
/// id and an unknown id apart, or a cached page keeps showing a card after its account was
/// blocked. Every one is the same "not found"; blocking takes the page down at once.
#[corlith_db::test]
async fn attack_card_pages_do_not_tell_accounts_apart(db: corlith_db::Db) {
    let app = api_app(db).await;
    let ctx = app.context();
    publishing(ctx).await;
    let ada = user(ctx, LOGIN, &[]).await;
    let item = article(ctx, "Notes", true, Some(&ada)).await;
    let id = card(ctx, &ada, true).await;
    let mut visitor = visitor(&app).await;
    let probes = [
        cards::page_path(id),
        cards::page_path(Uuid::now_v7()),
        cards::page_path(item.id),
        cards::page_path(ada.id),
    ];
    let api_probes: Vec<String> = [id, Uuid::now_v7(), item.id, ada.id]
        .iter()
        .map(|id| format!("/api/v1/cards/{id}"))
        .collect();
    let mut answers = Vec::new();
    for path in probes.iter().chain(api_probes.iter()) {
        let (status, _) = get(&mut visitor, path).await;
        answers.push(status);
    }
    assert!(
        answers
            .iter()
            .all(|status| *status == StatusCode::NOT_FOUND),
        "private cards are not found like unknown ids: {answers:?}"
    );
    // Public, with one public field: not before the account agrees to the new terms
    // (eighteenth review J3), then shown, and only that field.
    settings(ctx, Pages::Chosen, true, &["biography"]).await;
    assert_eq!(get(&mut visitor, &probes[0]).await.0, StatusCode::NOT_FOUND);
    card(ctx, &ada, true).await;
    let page = visitor.inertia_get(&probes[0]).await;
    assert_eq!(page.status, StatusCode::OK);
    // Never offered to search engines (eighteenth review J5).
    assert_eq!(page.header("x-robots-tag"), Some("noindex, nofollow"));
    let page = page.page();
    assert_eq!(page.component, "Site/Card");
    assert_eq!(page.props["layout"]["meta"]["noindex"], json!(true));
    assert_eq!(page.props["card"]["title"], "Ada Lovelace");
    let text = serde_json::to_string(&page.props).expect("json");
    assert!(text.contains("Writes compilers."));
    assert!(
        !text.contains("example.org/ada"),
        "a field kept for the account"
    );
    assert!(!text.contains(LOGIN) && !text.contains("@example.com"));
    let api = visitor.get(&api_probes[0]).await;
    assert_eq!(api.status, StatusCode::OK);
    assert_eq!(api.json()["name"], "Ada Lovelace");
    assert!(api.json()["fields"].get("links").is_none());
    // Blocked: gone at once, the cached page with it; deleted: gone for good.
    governance::set_user_status(ctx, &Actor::testing_operator(), ada.id, UserStatus::Blocked)
        .await
        .expect("blocked");
    assert_eq!(get(&mut visitor, &probes[0]).await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        visitor.get(&api_probes[0]).await.status,
        StatusCode::NOT_FOUND
    );
    let page = visitor
        .inertia_get(&format!("/content/{}", item.id))
        .await
        .page();
    assert_eq!(page.props["entity"]["owner"], Value::Null, "no byline");
    governance::delete_user(ctx, &Actor::testing_operator(), ada.id)
        .await
        .expect("deleted");
    assert_eq!(get(&mut visitor, &probes[0]).await.0, StatusCode::NOT_FOUND);
    assert!(ctx.entities.get_raw(id).await.is_err());
}

/// Exploit: a limited people administrator rewrites the card of an administrator (whose
/// roles it does not cover) through the people pages, or a session that has not confirmed
/// it is its account changes a covered account's card. Both are refused; with the step-up a
/// covered account's card changes — but is never turned on by anyone but its account
/// (eighteenth review J2: `attack_an_administrator_cannot_turn_on_someone_elses_card`).
#[corlith_db::test]
async fn attack_a_limited_people_administrator_cannot_rewrite_another_card(db: corlith_db::Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(
        ctx,
        "people",
        &["admin.access", "user.administer", "user.view"],
    )
    .await;
    let boss = admin(ctx).await;
    let _manager = user(ctx, "manager", &["people"]).await;
    let plain = user(ctx, "plain", &[]).await;
    let body = json!({ "title": "Defaced", "published": true, "fields": {} });
    let mut client = login(&app, "manager").await;
    let path = format!("/admin/people/{}/card", boss.id);
    let response = send(&mut client, Method::PUT, &path, body.clone(), &path).await;
    assert_eq!(
        response.status,
        StatusCode::FORBIDDEN,
        "{}",
        response.text()
    );
    assert!(cards::card_of(ctx, boss.id).await.expect("reads").is_none());
    // Signed in but not stepped up: refused, keyed `step_up`.
    let mut session = sign_in(&app, "manager").await;
    let path = format!("/admin/people/{}/card", plain.id);
    session.inertia_get(&path).await;
    let response = send(&mut session, Method::PUT, &path, body.clone(), &path).await;
    let errors = errors_after(&mut session, &response, &path).await;
    assert!(errors.get("step_up").is_some(), "{errors}");
    assert!(
        cards::card_of(ctx, plain.id)
            .await
            .expect("reads")
            .is_none()
    );
    // Stepped up, a covered account: saved, but not turned on (it asked for it).
    let response = send(&mut client, Method::PUT, &path, body, &path).await;
    assert_redirect(&response, 303, &path);
    let saved = cards::card_of(ctx, plain.id)
        .await
        .expect("reads")
        .expect("saved");
    assert_eq!(saved.title, "Defaced");
    assert!(!saved.status, "only the account turns its card on");
}

/// Eighteenth review J11. Exploit: a site keeps a field out of the card's default entry form
/// and offers it in a second form for staff, believing that makes it theirs to set; an
/// account names the second form in its own save and sets the field. One's own card is
/// always edited in the default form.
#[corlith_db::test]
async fn an_account_cannot_choose_a_card_entry_form_to_set_extra_fields(db: corlith_db::Db) {
    use corlith_display::{EntryForm, FormComponent};
    let app = app(db).await;
    let ctx = app.context();
    let plain = user(ctx, "plain", &[]).await;
    let form = |form: &str, components: Vec<FormComponent>, hidden: Vec<&str>| EntryForm {
        entity_type: name(cards::CARD),
        subtype: name(cards::CARD),
        name: name(form),
        label: form.to_owned(),
        components,
        hidden: hidden.into_iter().map(name).collect(),
        sections: Vec::new(),
    };
    let links = FormComponent {
        field: name("links"),
        input: name("text_line"),
        settings: json!({}),
        required: false,
        help: String::new(),
        section: None,
    };
    corlith_kernel::display::save_entry_form(
        ctx,
        &Actor::testing_operator(),
        form("default", Vec::new(), vec!["links"]),
    )
    .await
    .expect("default form");
    corlith_kernel::display::save_entry_form(
        ctx,
        &Actor::testing_operator(),
        form("staff", vec![links], Vec::new()),
    )
    .await
    .expect("staff form");
    let mut client = login(&app, "plain").await;
    let form_page = page(
        &mut client,
        "/admin/account/card?form=staff",
        "Admin/People/Card",
    )
    .await;
    assert_eq!(form_page.props["entry_form"]["name"], "default");
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/account/card",
        json!({ "title": "Plain", "published": false, "entry_form": "staff",
                "fields": { "links": ["https://example.org/verified"] } }),
        "/admin/account/card",
    )
    .await;
    assert_redirect(&response, 303, "/admin/account/card");
    let saved = cards::card_of(ctx, plain.id)
        .await
        .expect("reads")
        .expect("saved");
    assert!(
        !serde_json::to_string(&saved.fields)
            .expect("json")
            .contains("verified"),
        "a field the default form does not offer is not the account's to set"
    );
}

/// An account without the admin area edits its own card; nobody else's form opens for it.
#[corlith_db::test]
async fn an_account_edits_its_own_card_without_the_admin_area(db: corlith_db::Db) {
    let app = app(db).await;
    let ctx = app.context();
    let plain = user(ctx, "plain", &[]).await;
    let other = user(ctx, "other", &[]).await;
    let mut client = login(&app, "plain").await;
    let page = page(&mut client, "/admin/account/card", "Admin/People/Card").await;
    assert_eq!(page.props["own"], true);
    assert_eq!(page.props["entity"], Value::Null);
    // It may not turn its card on (`cards.publish_own` is granted to nobody on install), and
    // the form carries the terms a save agrees to.
    assert_eq!(page.props["can_publish"], false);
    assert_eq!(page.props["card_settings"]["terms"]["pages"], "hidden");
    assert_eq!(page.props["card_settings"]["consent_behind"], false);
    // The form's own props (the shared `auth` prop carries the signed-in account's own
    // details, as on every page): never the address.
    for key in ["account", "entity", "subtype", "card_settings"] {
        let text = serde_json::to_string(&page.props[key]).expect("json");
        assert!(
            !text.contains("plain@example.com"),
            "{key} carries the address"
        );
    }
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/account/card",
        json!({ "title": "Plain Person", "published": false, "fields": { "links": ["https://example.org/p"] } }),
        "/admin/account/card",
    )
    .await;
    assert_redirect(&response, 303, "/admin/account/card");
    let saved = cards::card_of(ctx, plain.id)
        .await
        .expect("reads")
        .expect("saved");
    assert_eq!(saved.title, "Plain Person");
    assert_eq!(saved.owner_id, Some(plain.id));
    let other_form = format!("/admin/people/{}/card", other.id);
    assert_eq!(
        client.inertia_get(&other_form).await.status,
        StatusCode::FORBIDDEN
    );
}

/// An account translates its own card from its form: the language switcher, a translation's
/// form offering its per-language fields only (a shared field sent anyway is refused and
/// nothing of it is stored), the save, and the removal; a language the site does not have is
/// not found.
#[corlith_db::test]
async fn an_account_translates_its_own_card_from_its_form(db: corlith_db::Db) {
    let app = app(db).await;
    let ctx = app.context();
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
    let mut subtype = cards::subtype(ctx).await.expect("subtype");
    for field in &mut subtype.fields {
        if field.name.as_str() == "biography" {
            field.per_language = true;
        }
    }
    ctx.entity_access
        .update_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("a per-language biography");
    let plain = user(ctx, "plain", &[]).await;
    let mut client = login(&app, "plain").await;
    // Before the card exists, there is nothing to translate.
    let first = page(&mut client, "/admin/account/card", "Admin/People/Card").await;
    assert_eq!(first.props["languages"], json!([]));
    assert_eq!(
        client
            .inertia_get("/admin/account/card?language=fr")
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    card(ctx, &plain, false).await;
    let own = page(&mut client, "/admin/account/card", "Admin/People/Card").await;
    let switcher = own.props["languages"]
        .as_array()
        .expect("languages")
        .clone();
    assert_eq!(switcher.len(), 2);
    assert_eq!(switcher[1]["code"], "fr");
    assert_eq!(switcher[1]["translated"], false);
    let french = "/admin/account/card?language=fr";
    let form = page(&mut client, french, "Admin/People/Card").await;
    assert_eq!(form.props["translation"]["code"], "fr");
    assert_eq!(form.props["translation"]["saved"], false);
    assert_eq!(form.props["action"], french);
    assert_eq!(form.props["can_publish"], false);
    let offered: Vec<&str> = form.props["entry_form"]["components"]
        .as_array()
        .expect("components")
        .iter()
        .filter_map(|component| component["field"].as_str())
        .collect();
    assert_eq!(offered, ["biography"], "only the per-language fields");
    // A shared field sent anyway is not the translation's: as every admin form, what the form
    // does not offer is not taken (the kernel refuses it outright: `card_translations.rs`).
    let card_now = cards::card_of(ctx, plain.id)
        .await
        .expect("reads")
        .expect("card");
    let saved = send(
        &mut client,
        Method::PUT,
        french,
        json!({ "title": "Plain (fr)", "published": true,
                "fields": { "biography": { "value": "Écrit des compilateurs.", "format": "plain" },
                            "links": ["https://evil.example"] } }),
        french,
    )
    .await;
    assert_redirect(&saved, 303, french);
    let translation = cards::translation_in(ctx, &card_now, "fr")
        .await
        .expect("reads")
        .expect("translated");
    assert_eq!(translation.title, "Plain (fr)");
    assert!(!translation.status, "a translation has no published state");
    assert_eq!(
        translation.fields["biography"]["value"],
        json!("Écrit des compilateurs.")
    );
    assert!(!translation.fields.contains_key("links"), "{translation:?}");
    assert_eq!(
        ctx.entities
            .get_raw(card_now.id)
            .await
            .expect("card")
            .fields["links"],
        json!(["https://example.org/ada"]),
        "the card's shared links are unchanged"
    );
    let reopened = page(&mut client, french, "Admin/People/Card").await;
    assert_eq!(reopened.props["translation"]["saved"], true);
    assert_eq!(
        reopened.props["entity"]["revision_id"],
        json!(translation.revision_id)
    );
    assert_eq!(
        client
            .inertia_get("/admin/account/card?language=xx")
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let removed = send(&mut client, Method::DELETE, french, json!({}), french).await;
    assert_redirect(&removed, 303, "/admin/account/card");
    assert!(
        cards::translation_in(ctx, &card_now, "fr")
            .await
            .expect("reads")
            .is_none()
    );
}

/// A field of the card that refers to items leaves out those the reader may not view, in the web API
/// as on its page, from its own account too (eighty-fifth review, beside CB3).
#[corlith_db::test]
async fn attack_a_card_names_no_hidden_item(db: corlith_db::Db) {
    use corlith_entity::FieldDefinition;
    let app = api_app(db).await;
    let ctx = app.context();
    publishing(ctx).await;
    let reading = FieldDefinition::new(name("reading"), "Reading", name("entity_reference"))
        .settings(json!({ "target_type": "content", "on_delete": "set_null" }))
        .cardinality(corlith_entity::Cardinality::Unlimited);
    let subtype = cards::subtype(ctx).await.expect("subtype");
    ctx.entity_access
        .update_subtype(&Actor::testing_operator(), subtype.with_field(reading))
        .await
        .expect("a field more");
    settings(ctx, Pages::Chosen, true, &["biography", "reading"]).await;
    let ada = user(ctx, LOGIN, &[]).await;
    let open = article(ctx, "Open", true, None).await.id;
    let item = article(ctx, "Hidden", true, None).await;
    let hidden = item.id;
    let principal = ctx.access.principal_for(Some(ada.id)).await.expect("ada");
    let agreed = cards::Consent::offered(
        &cards::settings(ctx).await.expect("settings"),
        &cards::subtype(ctx).await.expect("subtype"),
    );
    let edit = EntityEdit {
        title: "Ada Lovelace".to_owned(),
        published: true,
        fields: serde_json::Map::from_iter([("reading".to_owned(), json!([open, hidden]))]),
    };
    let actor = Actor::unattended(ada.id);
    let id = cards::save(ctx, &principal, &actor, ada.id, None, edit, Some(agreed))
        .await
        .expect("card saved")
        .id;
    ctx.entities
        .update(
            hidden,
            item.revision_id,
            corlith_entity::EntityData::new("Hidden").field("body", json!("Body text")),
            corlith_entity::RevisionMeta::default(),
        )
        .await
        .expect("taken down");
    let mut own = login(&app, LOGIN).await;
    let mut visitor = visitor(&app).await;
    for client in [&mut visitor, &mut own] {
        let answer = client.get(&format!("/api/v1/cards/{id}")).await;
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
        assert_eq!(answer.json()["fields"]["reading"], json!([open]));
        let page = client.inertia_get(&cards::page_path(id)).await;
        assert!(!page.text().contains(&hidden.to_string()));
    }
}
