//! Configuration translation on every backend: overlays of configuration text per language,
//! saved through the authority gate by the language's translators, exported and imported with
//! the rest of the configuration, and applied at read time by the one function every reader
//! goes through. The adversarial tests come first.

use std::collections::BTreeMap;
use std::sync::Arc;

use corlith_auth::{NewRole, NewUser, Principal, User};
use corlith_core::{Error, Identifier, ValidationErrors};
use corlith_db::Db;
use corlith_entity::config_translation::pointer;
use corlith_entity::{
    ConfigSchema, FieldDefinition, FormattedText, Members, Subtype, TranslatableText,
    overlay_document,
};
use corlith_kernel::config_transfer::{Documents, export_documents};
use corlith_kernel::governance::{self, Actor, AuditQuery, audit_log};
use corlith_kernel::language::configuration::{self, TRANSLATION_UPDATE};
use corlith_kernel::language::translation;
use corlith_kernel::language::{
    self, Direction, Language, LanguageSettings, LanguageSource, RequestLanguage,
};
use corlith_kernel::{App, AppBuilder, AppContext};
use corlith_theme::PageKind;
use serde_json::{Value, json};

const PASSWORD: &str = "correct horse battery staple";

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

async fn app(db: Db) -> App {
    AppBuilder::testing(db).build().await.expect("builds")
}

fn language(code: &str, name: &str, direction: Direction) -> Language {
    Language {
        code: code.into(),
        name: name.into(),
        direction,
        enabled: true,
        prefix: None,
        domain: None,
    }
}

/// English (the site language), French, German and Arabic.
fn languages() -> LanguageSettings {
    let mut settings = LanguageSettings::default();
    for (code, name, direction) in [
        ("fr", "Français", Direction::Ltr),
        ("de", "Deutsch", Direction::Ltr),
        ("ar", "العربية", Direction::Rtl),
    ] {
        settings.languages.push(language(code, name, direction));
    }
    settings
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

/// A translator of configuration into French only (and the basic format).
async fn french_translator(ctx: &AppContext) -> Actor {
    role(
        ctx,
        "config_fr",
        &[
            "language.fr.translate_configuration",
            "text.format.basic.use",
        ],
    )
    .await;
    Actor::unattended(user(ctx, "claire", &["config_fr"]).await.id)
}

async fn anonymous(ctx: &AppContext) -> Principal {
    ctx.access.principal_for(None).await.expect("principal")
}

/// Run `work` as a request in `code`.
async fn in_language<F: std::future::Future>(code: &str, work: F) -> F::Output {
    let settings = languages();
    let found = settings.language(code).expect("a configured language");
    translation::within(
        RequestLanguage {
            code: found.code.clone(),
            name: found.name.clone(),
            direction: found.direction,
            source: LanguageSource::Url,
            prefix: settings.prefix_of(found).to_owned(),
        },
        work,
    )
    .await
}

fn texts(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(key, text)| ((*key).to_owned(), (*text).to_owned()))
        .collect()
}

/// The site: its languages, settings, a content type, a menu, a listing, placements and a
/// stage set, all as stored originals in English.
async fn site(ctx: &AppContext) {
    language::save_settings(ctx, &Actor::testing_operator(), languages())
        .await
        .expect("languages");
    ctx.save_site(corlith_kernel::SiteConfig {
        slogan: String::new(),
        name: "Harbour News".into(),
        front_page_subtype: String::new(),
        visitor_account_links: true,
        icon: None,
        home_page: String::new(),
    })
    .await
    .expect("site");
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("report"), "Article")
                .with_field(
                    FieldDefinition::new(name("body"), "Body", name("long_text"))
                        .description("What the article says"),
                )
                .with_field(FieldDefinition::new(name("teaser"), "Teaser", name("text"))),
        )
        .await
        .expect("subtype");
    corlith_kernel::paths::create_menu(ctx, &Actor::testing_operator(), "nav", "Navigation")
        .await
        .expect("menu");
    corlith_kernel::paths::save_menu(
        ctx,
        &Actor::testing_operator(),
        "nav",
        "Navigation",
        serde_json::from_value(json!([
            { "id": "home", "title": "Home", "target": { "kind": "path", "path": "/" } },
            { "id": "docs", "title": "Docs", "target": { "kind": "url", "url": "https://example.org/docs" },
              "children": [ { "id": "faq", "title": "Questions", "target": { "kind": "path", "path": "/faq" } } ] }
        ]))
        .expect("links"),
    )
    .await
    .expect("links saved");
    corlith_kernel::themes::placements::save(
        ctx,
        &Actor::testing_operator(),
        serde_json::from_value(json!({ "placements": [
            { "id": "hello", "zone": "feature", "title": "Welcome", "piece": { "kind": "text", "text": "Fresh news\nevery day" } },
            { "id": "nav", "zone": "navigation", "title": "Sections", "piece": { "kind": "menu", "menu": "nav" } }
        ] }))
        .expect("placements"),
    )
    .await
    .expect("placements saved");
    corlith_kernel::listings::save(
        ctx,
        &Actor::testing_operator(),
        serde_json::from_value(json!({
                "name": "news", "label": "News", "description": "Every article",
                "entity_type": "content", "subtypes": ["report"],
                "criteria": { "match": "all", "items": [
                    { "kind": "condition", "on": "title", "op": "contains", "value": "harbour" }
                ] },
                "visitor_filters": [ { "key": "kind", "label": "Kind", "on": "title", "op": "contains",
                    "choices": [ { "value": "storm", "label": "Storms" } ] } ],
                "visitor_sorts": [ { "key": "newest", "label": "Newest", "sort": [ { "by": "created", "descending": true } ] } ],
                "show": { "style": "fields", "fields": ["teaser"] },
                "empty_text": "Nothing yet",
                "page": { "path": "/news", "title": "All the news", "description": "From the harbour" }
        }))
        .expect("listing"),
        true,
    )
    .await
    .expect("listing saved");
    ctx.config
        .set(
            "stage_set.review",
            &json!({
                "name": "review", "label": "Review", "description": "Two steps",
                "stages": [
                    { "name": "draft", "label": "Draft", "live": false },
                    { "name": "live", "label": "Published", "live": true }
                ],
                "start": "draft",
                "moves": [ { "name": "publish", "label": "Publish", "from": ["draft"], "to": "live" } ],
                "subtypes": []
            }),
        )
        .await
        .expect("stage set");
    // A front page, so that the settings hold a name a translation might go for (AM9).
    ctx.save_site(corlith_kernel::SiteConfig {
        front_page_subtype: "report".into(),
        ..ctx.site().await.expect("site")
    })
    .await
    .expect("front page");
}

/// The resolved link `id` of a menu (links are ordered by position, then title).
fn link(links: &Value, id: &str) -> Value {
    links
        .as_array()
        .expect("links")
        .iter()
        .find(|link| link["id"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("no link {id} in {links}"))
}

fn refused_as_invalid(result: Result<(), Error>) -> ValidationErrors {
    match result {
        Err(Error::Validation(errors)) => errors,
        other => panic!("expected a validation error, got {other:?}"),
    }
}

async fn stored(ctx: &AppContext, code: &str, original: &str) -> Option<Value> {
    ctx.config
        .get(&overlay_document(code, original))
        .await
        .expect("read")
}

/// Every exported document with `changes` (`None` deletes), as import documents.
async fn with_changes(ctx: &AppContext, changes: &[(&str, Option<Value>)]) -> Documents {
    let mut all: BTreeMap<String, Value> = export_documents(ctx, &Actor::testing_operator())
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

/// What an overlay would try to change beyond text, per document: structure and behaviour.
fn structural_keys() -> Vec<(&'static str, &'static str, &'static str)> {
    vec![
        // A field type, a required flag, an entity type: structure.
        ("subtype.content.report", "fields.body.field_type", "json"),
        ("subtype.content.report", "fields.body.required", "true"),
        ("subtype.content.report", "entity_type", "user"),
        // A path, a URL, a link target: where visitors go.
        ("menu.nav", "links.home.target.path", "/admin"),
        ("menu.nav", "links.docs.target.url", "https://evil.example"),
        ("listing.news", "page.path", "/admin"),
        // A criteria value, a choice's value: what is selected.
        ("listing.news", "criteria.items.0.value", "secret"),
        (
            "listing.news",
            "visitor_filters.kind.choices.storm.value",
            "x",
        ),
        // A move's name (its generated permission) and target: who may do what.
        ("stage_set.review", "moves.publish.name", "anything"),
        ("stage_set.review", "moves.publish.to", "draft"),
        ("stage_set.review", "stages.live.live", "false"),
        // A piece's kind and its conditions: what is shown, and to whom.
        ("theme.placements", "placements.hello.piece.kind", "content"),
        (
            "theme.placements",
            "placements.hello.conditions.roles",
            "administrator",
        ),
        // The site's settings: one language shows what every language shows but the name
        // (forty-sixth review AM9).
        ("system.site", "visitor_account_links", "false"),
        ("system.site", "home_page", "/admin"),
        ("system.site", "front_page_subtype", "report"),
        // An HTML-capable document (a text format's allow-list): nothing in it is text.
        ("text.format.basic", "policy.elements", "script"),
    ]
}

// ---------------------------------------------------------------------------------------
// Exploits
// ---------------------------------------------------------------------------------------

#[corlith_db::test]
async fn an_overlay_cannot_change_structure_or_behaviour_on_save(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    for (document, key, text) in structural_keys() {
        let result = configuration::save(
            ctx,
            &Actor::testing_operator(),
            "fr",
            document,
            texts(&[(key, text)]),
        )
        .await;
        match result {
            Err(Error::Validation(errors)) => {
                assert!(
                    !errors.get(&format!("texts.{key}")).is_empty()
                        || !errors.get("document").is_empty(),
                    "{document} {key}: {errors}"
                );
            }
            other => panic!("{document} {key}: expected a refusal, got {other:?}"),
        }
        assert_eq!(stored(ctx, "fr", document).await, None, "{document} {key}");
    }
    // Overlays are never overlaid, and an unknown document is not found.
    assert!(matches!(
        configuration::save(
            ctx,
            &Actor::testing_operator(),
            "fr",
            "config_translation.de.menu.nav",
            texts(&[("texts", "x")])
        )
        .await,
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        configuration::save(
            ctx,
            &Actor::testing_operator(),
            "fr",
            "menu.nope",
            texts(&[("label", "x")])
        )
        .await,
        Err(Error::NotFound(_))
    ));
}

/// Sixteenth review G14 retires a move's grants when the move comes to mean something else (its
/// starting stages, its target or the target's liveness, the own-work rule, the note). An
/// overlay of a stage set changes labels only: none of those can be reached through it, the
/// stored set is untouched, the move's permission and every grant of it stay, and a set shown
/// in French has moves meaning exactly what the stored ones mean.
#[corlith_db::test]
async fn a_stage_set_overlay_changes_labels_only_and_no_moves_meaning(db: Db) {
    use corlith_kernel::stages;
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let original = ctx.stages.get("review").await.expect("read").expect("set");
    stages::config::save(ctx, &Actor::testing_operator(), original.clone(), false)
        .await
        .expect("declared");
    role(ctx, "reviewer", &[]).await;
    governance::grant(
        ctx,
        &Actor::testing_operator(),
        "reviewer",
        "stage_move.review.publish",
        true,
    )
    .await
    .expect("granted");
    let declared = ctx
        .permissions
        .get("stage_move.review.publish")
        .expect("declared");
    // What would change a move's meaning is not translatable.
    for key in [
        "moves.publish.from",
        "moves.publish.from.0",
        "moves.publish.to",
        "moves.publish.not_by_author",
        "moves.publish.note_required",
        "stages.live.live",
        "stages.live.name",
        "start",
        "subtypes",
    ] {
        let errors = refused_as_invalid(
            configuration::save(
                ctx,
                &Actor::testing_operator(),
                "fr",
                "stage_set.review",
                texts(&[(key, "draft")]),
            )
            .await,
        );
        assert!(
            !errors.get(&format!("texts.{key}")).is_empty(),
            "{key}: {errors}"
        );
    }
    // Its labels are.
    configuration::save(
        ctx,
        &Actor::testing_operator(),
        "fr",
        "stage_set.review",
        texts(&[
            ("label", "Relecture"),
            ("stages.live.label", "Publié"),
            ("moves.publish.label", "Publier"),
        ]),
    )
    .await
    .expect("labels translated");
    let meaning = |set: &stages::StageSet| -> Vec<(String, Vec<String>, String, bool, bool, bool)> {
        set.moves
            .iter()
            .map(|mv| {
                (
                    mv.name.to_string(),
                    mv.from.iter().map(ToString::to_string).collect(),
                    mv.to.to_string(),
                    set.stage(mv.to.as_str()).is_some_and(|stage| stage.live),
                    mv.not_by_author,
                    mv.note_required,
                )
            })
            .collect()
    };
    let stored = ctx.stages.get("review").await.expect("read").expect("set");
    assert_eq!(stored, original, "the stored set is the original");
    let shown = in_language("fr", ctx.stages.shown(stored.clone())).await;
    assert_eq!(
        shown.move_named("publish").expect("publish").label,
        "Publier"
    );
    assert_eq!(
        meaning(&shown),
        meaning(&original),
        "the moves mean the same"
    );
    assert_eq!(
        shown
            .stages
            .iter()
            .map(|stage| (&stage.name, stage.live))
            .collect::<Vec<_>>(),
        original
            .stages
            .iter()
            .map(|stage| (&stage.name, stage.live))
            .collect::<Vec<_>>()
    );
    // The permission is the same one, and its grant stands — also after the set is saved
    // again, as an edit of it would (G14 sees no change of meaning).
    stages::config::save(ctx, &Actor::testing_operator(), stored, false)
        .await
        .expect("saved again");
    let now = ctx
        .permissions
        .get("stage_move.review.publish")
        .expect("still declared");
    assert_eq!(now.restricted, declared.restricted);
    let grants = ctx.roles.permissions_of("reviewer").await.expect("grants");
    assert!(
        grants
            .iter()
            .any(|grant| grant == "stage_move.review.publish"),
        "{grants:?}"
    );
}

#[corlith_db::test]
async fn an_overlay_cannot_change_structure_or_behaviour_on_import(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    for (document, key, text) in structural_keys() {
        let overlay = overlay_document("fr", document);
        let documents = with_changes(
            ctx,
            &[(overlay.as_str(), Some(json!({ "texts": { key: text } })))],
        )
        .await;
        let refused =
            governance::import_config(ctx, &Actor::testing_operator(), documents, false).await;
        assert!(
            matches!(refused, Err(Error::Validation(_))),
            "{document} {key}: {refused:?}"
        );
        assert_eq!(stored(ctx, "fr", document).await, None, "{document} {key}");
    }
    // Neither a second key at the document's top level nor an overlay of an overlay.
    for (overlay, data) in [
        (
            overlay_document("fr", "menu.nav"),
            json!({ "texts": { "label": "Menu" }, "links": [] }),
        ),
        (
            "config_translation.fr.config_translation.de.menu.nav".to_owned(),
            json!({ "texts": {} }),
        ),
        (
            overlay_document("fr", "menu.missing"),
            json!({ "texts": { "label": "Menu" } }),
        ),
        // The site language is the originals' own: no overlay.
        (
            overlay_document("en", "menu.nav"),
            json!({ "texts": { "label": "Menu" } }),
        ),
        // A language the site does not have.
        (
            overlay_document("it", "menu.nav"),
            json!({ "texts": { "label": "Menu" } }),
        ),
    ] {
        let documents = with_changes(ctx, &[(overlay.as_str(), Some(data.clone()))]).await;
        let refused =
            governance::import_config(ctx, &Actor::testing_operator(), documents, false).await;
        assert!(refused.is_err(), "{overlay}: {data}");
        assert_eq!(ctx.config.get(&overlay).await.expect("read"), None);
    }
}

#[corlith_db::test]
async fn an_overlay_stored_directly_changes_only_text_when_read(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    // Written past every check (a direct database edit): every hostile key and text.
    let mut hostile: BTreeMap<&str, serde_json::Map<String, Value>> = BTreeMap::new();
    for (document, key, text) in structural_keys() {
        hostile
            .entry(document)
            .or_default()
            .insert(key.to_owned(), json!(text));
    }
    hostile
        .entry("menu.nav")
        .or_default()
        .insert("links.home.title".into(), json!("Acc\u{202e}ueil"));
    hostile
        .entry("subtype.content.report")
        .or_default()
        .insert("label".into(), json!("Two\nlines"));
    for (document, map) in &hostile {
        ctx.config
            .set(&overlay_document("fr", document), &json!({ "texts": map }))
            .await
            .expect("stored directly");
    }
    for document in hostile.keys() {
        let original = ctx
            .config
            .get(document)
            .await
            .expect("read")
            .expect("original");
        let shown = ctx
            .config
            .get_in(document, Some("fr"))
            .await
            .expect("read")
            .expect("shown");
        assert_eq!(shown, original, "{document}");
        let cached = ctx
            .config_translations
            .localize_value(Some("fr"), document, original.clone())
            .await;
        assert_eq!(cached, original, "{document}");
    }
    // What visitors are given is the original's in every respect.
    let menus = in_language(
        "fr",
        corlith_kernel::paths::resolved_menus(ctx, &anonymous(ctx).await),
    )
    .await
    .expect("menus");
    let nav = serde_json::to_value(&menus["nav"]).expect("json");
    assert_eq!(link(&nav, "home")["title"], "Home");
    assert_eq!(link(&nav, "home")["href"], "/");
    assert_eq!(link(&nav, "docs")["href"], "https://example.org/docs");
}

#[corlith_db::test]
async fn a_translator_for_one_language_cannot_write_another(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let claire = french_translator(ctx).await;
    configuration::save(
        ctx,
        &claire,
        "fr",
        "menu.nav",
        texts(&[("label", "Navigation (fr)")]),
    )
    .await
    .expect("French is hers");
    for code in ["de", "ar"] {
        let refused =
            configuration::save(ctx, &claire, code, "menu.nav", texts(&[("label", "Menü")])).await;
        assert!(
            matches!(refused, Err(Error::AccessDenied(_))),
            "{code}: {refused:?}"
        );
        assert_eq!(stored(ctx, code, "menu.nav").await, None);
    }
    // Nor through an import: German's overlay needs German's permission.
    let documents = with_changes(
        ctx,
        &[(
            overlay_document("de", "menu.nav").as_str(),
            Some(json!({ "texts": { "label": "Menü" } })),
        )],
    )
    .await;
    let mine: Documents = {
        let dir = tempfile::tempdir().expect("dir");
        for name in documents.names() {
            if name.starts_with("config_translation.de.") {
                std::fs::write(
                    dir.path().join(format!("{name}.yml")),
                    "texts:\n  label: Menü\n",
                )
                .expect("written");
            }
        }
        Documents::from_dir(dir.path()).expect("documents")
    };
    let refused = governance::import_config(ctx, &claire, mine, false).await;
    assert!(
        matches!(refused, Err(Error::AccessDenied(_))),
        "{refused:?}"
    );
    assert_eq!(stored(ctx, "de", "menu.nav").await, None);
    // A content translator into French translates no configuration.
    role(ctx, "content_fr", &["language.fr.translate"]).await;
    let bruno = Actor::unattended(user(ctx, "bruno", &["content_fr"]).await.id);
    assert!(matches!(
        configuration::save(ctx, &bruno, "fr", "menu.nav", texts(&[("label", "x")])).await,
        Err(Error::AccessDenied(_))
    ));
    // Her export holds French overlays only, and none of the originals.
    let exported = export_documents(ctx, &claire).await.expect("export");
    assert_eq!(
        exported.keys().collect::<Vec<_>>(),
        [&overlay_document("fr", "menu.nav")]
    );
}

#[corlith_db::test]
async fn overlay_text_with_hidden_characters_is_refused(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    for text in [
        "Acc\u{202e}ueil",
        "Acc\u{2066}ueil\u{2069}",
        "Acc\u{200b}ueil",
        "Acc\u{feff}ueil",
        "Acc\u{0007}ueil",
        "Deux\nlignes",
    ] {
        let errors = refused_as_invalid(
            configuration::save(
                ctx,
                &Actor::testing_operator(),
                "fr",
                "menu.nav",
                texts(&[("links.home.title", text)]),
            )
            .await,
        );
        assert!(!errors.get("texts.links.home.title").is_empty(), "{text:?}");
        let documents = with_changes(
            ctx,
            &[(
                overlay_document("fr", "menu.nav").as_str(),
                Some(json!({ "texts": { "links.home.title": text } })),
            )],
        )
        .await;
        assert!(
            governance::import_config(ctx, &Actor::testing_operator(), documents, false)
                .await
                .is_err(),
            "{text:?}"
        );
        assert_eq!(stored(ctx, "fr", "menu.nav").await, None);
    }
    // Directional marks a right-to-left language needs are text.
    configuration::save(
        ctx,
        &Actor::testing_operator(),
        "ar",
        "menu.nav",
        texts(&[("links.home.title", "\u{200f}الرئيسية")]),
    )
    .await
    .expect("marks are allowed");
    // Too long for the member.
    let errors = refused_as_invalid(
        configuration::save(
            ctx,
            &Actor::testing_operator(),
            "fr",
            "menu.nav",
            texts(&[(
                "label",
                &"x".repeat(corlith_paths::menu::MAX_TITLE_CHARS + 1),
            )]),
        )
        .await,
    );
    assert!(!errors.get("texts.label").is_empty());
}

/// A document family with a formatted member, for the formatted-text rules.
#[derive(Debug)]
struct NoticeSchema;

impl ConfigSchema for NoticeSchema {
    fn prefix(&self) -> &str {
        "notice."
    }

    fn validate(&self, _name: &str, _data: &Value, _current: Option<&Value>) -> ValidationErrors {
        ValidationErrors::new()
    }

    fn rename_subtype(
        &self,
        _name: &str,
        _data: &Value,
        _rename: &corlith_entity::SubtypeRename,
    ) -> Option<(String, Value)> {
        None
    }

    fn translatable(&self, _name: &str, data: &Value) -> Vec<TranslatableText> {
        let mut members = Members::new(data);
        members.line("title", pointer(&["title"]), 100);
        members.formatted("body", pointer(&["body"]), 1000);
        members.finish()
    }
}

#[corlith_db::test]
async fn overlay_text_is_shown_exactly_like_the_original(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let claire = french_translator(ctx).await;
    // A plain member: markup is text, given to the page as the string it is.
    configuration::save(
        ctx,
        &claire,
        "fr",
        "theme.placements",
        texts(&[(
            "placements.hello.text",
            "<script>alert(1)</script> & <b>news</b>",
        )]),
    )
    .await
    .expect("saved");
    let page = corlith_kernel::themes::placements::page_context("/", PageKind::Home, None, "fr");
    let pieces = in_language(
        "fr",
        corlith_kernel::themes::placements::pieces(ctx, &anonymous(ctx).await, &page),
    )
    .await;
    assert_eq!(
        pieces["feature"][0]["text"],
        "<script>alert(1)</script> & <b>news</b>"
    );
    assert_eq!(pieces["feature"][0]["kind"], "text");
    // A formatted member: its value is translated, its format kept, and it is rendered through
    // the same format and sanitiser as the original.
    ctx.config.register_schema(Arc::new(NoticeSchema));
    for (document, format) in [("notice.basic", "basic"), ("notice.rich", "rich")] {
        ctx.config
            .set(
                document,
                &json!({ "title": "Notice", "body": { "value": "<p>Hello</p>", "format": format } }),
            )
            .await
            .expect("original");
    }
    configuration::save(
        ctx,
        &claire,
        "fr",
        "notice.basic",
        texts(&[("body", "<p>Bonjour</p><script>alert(1)</script>")]),
    )
    .await
    .expect("her format");
    let shown = ctx
        .config
        .get_in("notice.basic", Some("fr"))
        .await
        .expect("read")
        .expect("shown");
    assert_eq!(shown["body"]["format"], "basic");
    let body: FormattedText = serde_json::from_value(shown["body"].clone()).expect("formatted");
    let html = ctx.text.render(&body).await;
    assert!(html.as_str().contains("Bonjour"), "{}", html.as_str());
    assert!(!html.as_str().contains("<script"), "{}", html.as_str());
    // A format the translator may not use is refused.
    let errors = refused_as_invalid(
        configuration::save(
            ctx,
            &claire,
            "fr",
            "notice.rich",
            texts(&[("body", "<p>Riche</p>")]),
        )
        .await,
    );
    assert!(!errors.get("texts").is_empty(), "{errors}");
    assert_eq!(stored(ctx, "fr", "notice.rich").await, None);
    // Text only: the plain title of the same document is hers to translate.
    configuration::save(
        ctx,
        &claire,
        "fr",
        "notice.rich",
        texts(&[("title", "Avis")]),
    )
    .await
    .expect("plain text needs no format");
}

// ---------------------------------------------------------------------------------------
// Storage, permissions, import and export
// ---------------------------------------------------------------------------------------

#[corlith_db::test]
async fn overlays_are_saved_through_the_gate_and_audited(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let claire = french_translator(ctx).await;
    configuration::save(
        ctx,
        &claire,
        "fr",
        "subtype.content.report",
        texts(&[
            ("label", " Article (fr) "),
            ("fields.body.label", "Corps"),
            ("description", ""),
        ]),
    )
    .await
    .expect("saved");
    assert_eq!(
        stored(ctx, "fr", "subtype.content.report").await,
        // Each text with the original it translates (seventeenth review H7).
        Some(json!({
            "texts": { "fields.body.label": "Corps", "label": "Article (fr)" },
            "of": { "fields.body.label": { "text": "Body" }, "label": { "text": "Article" } }
        }))
    );
    let records = audit_log(
        ctx,
        &AuditQuery {
            action: Some(TRANSLATION_UPDATE.name().to_owned()),
            limit: 50,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit");
    assert_eq!(records.total, 1);
    // No text left: the overlay is removed.
    configuration::save(
        ctx,
        &claire,
        "fr",
        "subtype.content.report",
        BTreeMap::new(),
    )
    .await
    .expect("removed");
    assert_eq!(stored(ctx, "fr", "subtype.content.report").await, None);
    // Not into the site language, nor a language the site does not have.
    for code in ["en", "it"] {
        let errors = refused_as_invalid(
            configuration::save(
                ctx,
                &Actor::testing_operator(),
                code,
                "menu.nav",
                texts(&[("label", "x")]),
            )
            .await,
        );
        assert!(!errors.get("language").is_empty(), "{code}");
    }
}

#[corlith_db::test]
async fn permissions_are_declared_per_language_and_retired_with_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    for code in ["en", "fr", "de", "ar"] {
        let permission = ctx
            .permissions
            .get(&configuration::permission(code))
            .unwrap_or_else(|| panic!("{code} declared"));
        assert!(permission.restricted, "{code}");
    }
    role(ctx, "config_de", &["language.de.translate_configuration"]).await;
    let mut without_german = languages();
    without_german
        .languages
        .retain(|language| language.code != "de");
    language::save_settings(ctx, &Actor::testing_operator(), without_german)
        .await
        .expect("German removed");
    assert!(
        ctx.permissions
            .get(&configuration::permission("de"))
            .is_none()
    );
    let grants = ctx.roles.permissions_of("config_de").await.expect("grants");
    assert!(
        !grants
            .iter()
            .any(|permission| permission == "language.de.translate_configuration"),
        "{grants:?}"
    );
}

#[corlith_db::test]
async fn overlays_export_and_import_with_the_configuration(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    configuration::save(
        ctx,
        &Actor::testing_operator(),
        "fr",
        "menu.nav",
        texts(&[
            ("label", "Navigation (fr)"),
            ("links.faq.title", "Questions fréquentes"),
        ]),
    )
    .await
    .expect("saved");
    // The link is removed from the original: its translation is no longer exported.
    corlith_kernel::paths::save_menu(
        ctx,
        &Actor::testing_operator(),
        "nav",
        "Navigation",
        serde_json::from_value(json!([
            { "id": "home", "title": "Home", "target": { "kind": "path", "path": "/" } }
        ]))
        .expect("links"),
    )
    .await
    .expect("saved");
    let exported = export_documents(ctx, &Actor::testing_operator())
        .await
        .expect("export");
    let overlay = overlay_document("fr", "menu.nav");
    assert_eq!(
        exported.get(&overlay),
        Some(&json!({
            "texts": { "label": "Navigation (fr)" },
            "of": { "label": { "text": "Navigation" } }
        }))
    );
    // What was exported imports again (a dry run and the import itself), and an import with a
    // new text stores it. Every imported text names the original it translates (nineteenth
    // review K2).
    let documents = with_changes(ctx, &[]).await;
    governance::import_config(ctx, &Actor::testing_operator(), documents, true)
        .await
        .expect("dry run");
    let imported = json!({
        "texts": { "label": "Menu", "links.home.title": "Accueil" },
        "of": { "label": { "text": "Navigation" }, "links.home.title": { "text": "Home" } }
    });
    let documents = with_changes(ctx, &[(overlay.as_str(), Some(imported.clone()))]).await;
    governance::import_config(ctx, &Actor::testing_operator(), documents, false)
        .await
        .expect("imported");
    assert_eq!(stored(ctx, "fr", "menu.nav").await, Some(imported));
    // An import that leaves the overlay out deletes it (the operator administers it).
    let documents = with_changes(ctx, &[(overlay.as_str(), None)]).await;
    governance::import_config(ctx, &Actor::testing_operator(), documents, false)
        .await
        .expect("imported");
    assert_eq!(stored(ctx, "fr", "menu.nav").await, None);
}

// ---------------------------------------------------------------------------------------
// Reading: every family through the readers that show it
// ---------------------------------------------------------------------------------------

#[corlith_db::test]
async fn every_family_is_shown_in_the_request_language(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let op = Actor::testing_operator();
    configuration::save(
        ctx,
        &op,
        "fr",
        "system.site",
        texts(&[("name", "Nouvelles du port")]),
    )
    .await
    .expect("site");
    configuration::save(
        ctx,
        &op,
        "fr",
        "subtype.content.report",
        texts(&[
            ("label", "Article (fr)"),
            ("fields.teaser.label", "Accroche"),
            ("fields.body.description", "Ce que dit l'article"),
        ]),
    )
    .await
    .expect("subtype");
    configuration::save(
        ctx,
        &op,
        "fr",
        "listing.news",
        texts(&[
            ("page.title", "Toutes les nouvelles"),
            ("empty_text", "Rien encore"),
            ("visitor_filters.kind.label", "Genre"),
            ("visitor_filters.kind.choices.storm.label", "Tempêtes"),
            ("visitor_sorts.newest.label", "Plus récents"),
        ]),
    )
    .await
    .expect("listing");
    configuration::save(
        ctx,
        &op,
        "fr",
        "stage_set.review",
        texts(&[
            ("stages.draft.label", "Brouillon"),
            ("moves.publish.label", "Publier"),
        ]),
    )
    .await
    .expect("stages");
    // The site name.
    let site = in_language("fr", ctx.site_shown()).await.expect("site");
    assert_eq!(site.name, "Nouvelles du port");
    assert_eq!(
        in_language("de", ctx.site_shown())
            .await
            .expect("site")
            .name,
        "Harbour News"
    );
    // The stored settings, and what an edit form reads, stay the original.
    assert_eq!(
        in_language("fr", ctx.site()).await.expect("site").name,
        "Harbour News"
    );
    // The content type, as shown and as stored.
    let article = ctx
        .subtypes
        .get_in(&name("content"), &name("report"), Some("fr"))
        .await
        .expect("subtype");
    assert_eq!(article.label, "Article (fr)");
    assert_eq!(article.field("teaser").expect("teaser").label, "Accroche");
    assert_eq!(article.field("body").expect("body").label, "Body");
    assert_eq!(
        article.field("body").expect("body").description,
        "Ce que dit l'article"
    );
    let stored_subtype = ctx
        .subtypes
        .get(&name("content"), &name("report"))
        .await
        .expect("subtype");
    assert_eq!(stored_subtype.label, "Article");
    // A listing's text, and the shown fields' labels, through its description.
    let listing = corlith_kernel::listings::get(ctx, "news")
        .await
        .expect("listing");
    let prepared = corlith_kernel::listings::prepare(ctx, &listing)
        .await
        .expect("prepared");
    let described = corlith_kernel::listings::describe(ctx, &prepared, "fr", &languages()).await;
    assert_eq!(described["title"], "Toutes les nouvelles");
    assert_eq!(described["empty_text"], "Rien encore");
    assert_eq!(described["visitor_filters"][0]["label"], "Genre");
    assert_eq!(
        described["visitor_filters"][0]["choices"][0]["label"],
        "Tempêtes"
    );
    assert_eq!(
        described["visitor_filters"][0]["choices"][0]["value"],
        "storm"
    );
    assert_eq!(described["visitor_sorts"][0]["label"], "Plus récents");
    assert_eq!(described["show"]["fields"][0]["label"], "Accroche");
    assert_eq!(described["path"], "/fr/news");
    let english = corlith_kernel::listings::describe(ctx, &prepared, "en", &languages()).await;
    assert_eq!(english["title"], "All the news");
    assert_eq!(english["show"]["fields"][0]["label"], "Teaser");
    // Stage labels, as an item's stage is shown.
    let set = ctx.stages.get("review").await.expect("read").expect("set");
    let shown = in_language("fr", ctx.stages.shown(set.clone())).await;
    assert_eq!(shown.stage("draft").expect("draft").label, "Brouillon");
    assert_eq!(
        shown.move_named("publish").expect("publish").label,
        "Publier"
    );
    assert_eq!(shown.moves, {
        let mut moves = set.moves.clone();
        moves[0].label = "Publier".into();
        moves
    });
    assert_eq!(set.stage("draft").expect("draft").label, "Draft");
}

#[corlith_db::test]
async fn labels_reach_render_trees_and_entry_forms(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    configuration::save(
        ctx,
        &Actor::testing_operator(),
        "fr",
        "subtype.content.report",
        texts(&[
            ("fields.teaser.label", "Accroche"),
            ("fields.body.description", "Le corps"),
        ]),
    )
    .await
    .expect("saved");
    let subtype = ctx
        .subtypes
        .get(&name("content"), &name("report"))
        .await
        .expect("subtype");
    let admin = ctx
        .access
        .principal_for(Some(user(ctx, "root", &[]).await.id))
        .await
        .expect("principal");
    let mut root = admin.clone();
    root.is_admin = true;
    let offer = in_language("fr", ctx.display.offer(&root, &subtype, None, "default"))
        .await
        .expect("offer");
    let offered = serde_json::to_value(offer.items()).expect("json");
    let teaser = offered
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["key"] == "field:teaser")
        .expect("teaser");
    assert_eq!(teaser["label"], "Accroche");
    let english = in_language("en", ctx.display.offer(&root, &subtype, None, "default"))
        .await
        .expect("offer");
    let english = serde_json::to_value(english.items()).expect("json");
    assert!(english.to_string().contains("\"Teaser\""), "{english}");
    // The subtype handed to the form is unchanged: nothing localized is saved.
    assert_eq!(subtype.field("teaser").expect("teaser").label, "Teaser");
}

// ---------------------------------------------------------------------------------------
// Caches
// ---------------------------------------------------------------------------------------

#[corlith_db::test]
async fn cached_text_varies_by_language_and_follows_changes(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let op = Actor::testing_operator();
    configuration::save(
        ctx,
        &op,
        "fr",
        "theme.placements",
        texts(&[
            ("placements.hello.title", "Bienvenue"),
            ("placements.hello.text", "Des nouvelles"),
        ]),
    )
    .await
    .expect("placements");
    configuration::save(
        ctx,
        &op,
        "fr",
        "menu.nav",
        texts(&[("links.home.title", "Accueil")]),
    )
    .await
    .expect("menu");
    let visitor = anonymous(ctx).await;
    let pieces_in = |code: &'static str| {
        let visitor = visitor.clone();
        async move {
            let page =
                corlith_kernel::themes::placements::page_context("/", PageKind::Home, None, code);
            in_language(
                code,
                corlith_kernel::themes::placements::pieces(ctx, &visitor, &page),
            )
            .await
        }
    };
    let menus_in = |code: &'static str| {
        let visitor = visitor.clone();
        async move {
            let menus = in_language(code, corlith_kernel::paths::resolved_menus(ctx, &visitor))
                .await
                .expect("menus");
            serde_json::to_value(&menus["nav"]).expect("json")
        }
    };
    // French first, so the other languages would find its entries were the keys shared.
    for _ in 0..2 {
        assert_eq!(pieces_in("fr").await["feature"][0]["title"], "Bienvenue");
        assert_eq!(pieces_in("de").await["feature"][0]["title"], "Welcome");
        assert_eq!(pieces_in("en").await["feature"][0]["title"], "Welcome");
        assert_eq!(link(&menus_in("fr").await, "home")["title"], "Accueil");
        assert_eq!(link(&menus_in("de").await, "home")["title"], "Home");
        assert_eq!(
            in_language("de", ctx.site_shown())
                .await
                .expect("site")
                .name,
            "Harbour News"
        );
    }
    // A change of an overlay is seen at once, in its language only.
    configuration::save(
        ctx,
        &op,
        "fr",
        "theme.placements",
        texts(&[("placements.hello.title", "Bonjour")]),
    )
    .await
    .expect("changed");
    configuration::save(
        ctx,
        &op,
        "fr",
        "menu.nav",
        texts(&[("links.home.title", "Début")]),
    )
    .await
    .expect("changed");
    configuration::save(ctx, &op, "fr", "system.site", texts(&[("name", "Le port")]))
        .await
        .expect("site");
    assert_eq!(pieces_in("fr").await["feature"][0]["title"], "Bonjour");
    assert_eq!(
        pieces_in("fr").await["feature"][0]["text"],
        "Fresh news\nevery day"
    );
    assert_eq!(link(&menus_in("fr").await, "home")["title"], "Début");
    assert_eq!(
        in_language("fr", ctx.site_shown())
            .await
            .expect("site")
            .name,
        "Le port"
    );
    assert_eq!(pieces_in("de").await["feature"][0]["title"], "Welcome");
    // And so is its removal.
    configuration::save(ctx, &op, "fr", "menu.nav", BTreeMap::new())
        .await
        .expect("removed");
    assert_eq!(link(&menus_in("fr").await, "home")["title"], "Home");
}

// ---------------------------------------------------------------------------------------
// Nineteenth review K2 (and the seventeenth's H7 and H12, untested until now)
// ---------------------------------------------------------------------------------------

/// `notice.basic`, a document with a formatted body in `basic`, and its French translation
/// saved by a translator who may use `basic`.
async fn translated_notice(ctx: &AppContext) -> Actor {
    site(ctx).await;
    let claire = french_translator(ctx).await;
    ctx.config.register_schema(Arc::new(NoticeSchema));
    ctx.config
        .set(
            "notice.basic",
            &json!({ "title": "Notice", "body": { "value": "<p>Hello</p>", "format": "basic" } }),
        )
        .await
        .expect("original");
    configuration::save(
        ctx,
        &claire,
        "fr",
        "notice.basic",
        texts(&[("body", "<p>Bonjour</p>")]),
    )
    .await
    .expect("translated");
    claire
}

async fn french_body(ctx: &AppContext) -> String {
    let shown = ctx
        .config
        .get_in("notice.basic", Some("fr"))
        .await
        .expect("read")
        .expect("shown");
    shown["body"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// H12: a translation made under one format applied unfiltered once an administrator moved
/// its original to a wider one. It translates the original as it was, format included.
#[corlith_db::test]
async fn h12_a_translation_does_not_follow_its_original_into_a_wider_format(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    translated_notice(ctx).await;
    assert_eq!(french_body(ctx).await, "<p>Bonjour</p>");
    ctx.config
        .set(
            "notice.basic",
            &json!({ "title": "Notice", "body": { "value": "<p>Hello</p>", "format": "rich" } }),
        )
        .await
        .expect("the original moves to a wider format");
    assert_eq!(french_body(ctx).await, "<p>Hello</p>");
}

/// K2 (latent H12). Exploit: a translator imports a translation recorded against a future,
/// wider format of the original; it is inert until an administrator moves the original to that
/// format, then applies unfiltered. A text whose recorded original is not the original the
/// store holds is left out of the import.
#[corlith_db::test]
async fn an_imported_overlay_is_recorded_against_the_original_it_was_imported_for(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    translated_notice(ctx).await;
    let overlay = overlay_document("fr", "notice.basic");
    let forged = json!({
        "texts": { "title": "Avis", "body": "<p>Plus tard</p><script>alert(1)</script>" },
        "of": {
            "title": { "text": "Notice" },
            "body": { "text": "<p>Hello</p>", "format": "rich" }
        }
    });
    let documents = with_changes(ctx, &[(overlay.as_str(), Some(forged))]).await;
    governance::import_config(ctx, &Actor::testing_operator(), documents, false)
        .await
        .expect("imported");
    assert_eq!(
        stored(ctx, "fr", "notice.basic").await,
        Some(json!({ "texts": { "title": "Avis" }, "of": { "title": { "text": "Notice" } } })),
        "only the text recorded against the original the store holds is kept"
    );
    ctx.config
        .set(
            "notice.basic",
            &json!({ "title": "Notice", "body": { "value": "<p>Hello</p>", "format": "rich" } }),
        )
        .await
        .expect("the original moves to the forged format");
    assert_eq!(french_body(ctx).await, "<p>Hello</p>");
}

/// K2. Exploit: a translator imports a translation with no record of its original; it applies
/// whatever the original later becomes (a menu link's new title and target included). An
/// import must say which original every text translates.
#[corlith_db::test]
async fn an_imported_translation_without_its_record_is_refused(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    translated_notice(ctx).await;
    let overlay = overlay_document("fr", "notice.basic");
    let documents = with_changes(
        ctx,
        &[(
            overlay.as_str(),
            Some(json!({ "texts": { "title": "Avis pour toujours" } })),
        )],
    )
    .await;
    let refused =
        governance::import_config(ctx, &Actor::testing_operator(), documents, false).await;
    match refused {
        Err(Error::Validation(errors)) => {
            assert!(errors.to_string().contains("title"), "{errors}");
        }
        other => panic!("refused: {other:?}"),
    }
    assert_eq!(
        stored(ctx, "fr", "notice.basic").await,
        Some(json!({
            "texts": { "body": "<p>Bonjour</p>" },
            "of": { "body": { "text": "<p>Hello</p>", "format": "basic" } }
        })),
        "nothing was imported"
    );
}

/// H7, K2. Exploit: a translation its original left behind (written before translations went
/// with their originals) is adopted by the document a subtype rename moves onto its name. It is
/// deleted instead.
#[corlith_db::test]
async fn a_rename_does_not_adopt_an_orphaned_translation(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let orphan = overlay_document("fr", "subtype.content.news");
    ctx.config
        .set(&orphan, &json!({ "texts": { "label": "Rumeurs" } }))
        .await
        .expect("an orphan from before");
    corlith_kernel::subtype_rename::rename_subtype(
        ctx,
        &Actor::testing_operator(),
        &name("content"),
        &name("report"),
        name("news"),
    )
    .await
    .expect("renamed");
    assert_eq!(stored(ctx, "fr", "subtype.content.news").await, None);
    let shown = ctx
        .config
        .get_in("subtype.content.news", Some("fr"))
        .await
        .expect("read")
        .expect("the renamed subtype");
    assert_eq!(shown["label"], "Article");
}

/// Twenty-ninth review V2: every kind of configuration document — each registered schema — is
/// classified by the audit table with the readers of its own records, and every translatable
/// document the site holds is recorded, when translated, under an action of exactly those
/// readers. A schema added without a classification fails here; until it is classified, its
/// translations are recorded under the readers of an unknown action's records, never under the
/// action every auditor reads.
#[corlith_db::test]
async fn every_translatable_document_kind_is_read_by_its_originals_readers(db: Db) {
    use corlith_kernel::governance::Readers;
    use corlith_kernel::governance::actions::{self, *};
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    // The readers of each kind's own records, by the action they are recorded under: the
    // test's own account of the site, kept apart from the table it checks.
    let own: &[(&str, Readers)] = &[
        ("system.site", Readers::Auditors),
        ("editorial.", EDITORIAL_SETTINGS_UPDATE.readers()),
        ("language.", LANGUAGE_SETTINGS_UPDATE.readers()),
        ("listing.", LISTING_UPDATE.readers()),
        ("stage_set.", STAGE_SET_UPDATE.readers()),
        ("search.settings", SEARCH_SETTINGS_UPDATE.readers()),
        ("card.settings", CARD_SETTINGS_UPDATE.readers()),
        ("media.films", MEDIA_FILMS_UPDATE.readers()),
        ("media.renditions", MEDIA_RENDITIONS_UPDATE.readers()),
        ("theme.", THEME_SETTINGS_UPDATE.readers()),
        ("theme.placements", THEME_PLACEMENTS_UPDATE.readers()),
        ("interface.", INTERFACE_OVERRIDES_UPDATE.readers()),
        ("paths.", PATTERN_UPDATE.readers()),
        ("menu.", MENU_UPDATE.readers()),
        ("design.", DESIGN_SITE_UPDATE.readers()),
        ("text.format.", TEXT_FORMAT_UPDATE.readers()),
        ("subtype.", SUBTYPE_UPDATE.readers()),
        ("presentation.", PRESENTATION_UPDATE.readers()),
        ("entry_form.", ENTRY_FORM_UPDATE.readers()),
    ];
    let expected = |document: &str| {
        own.iter()
            .filter(|(prefix, _)| document.starts_with(prefix))
            .max_by_key(|(prefix, _)| prefix.len())
            .map(|(_, readers)| *readers)
    };
    // Every registered kind is classified, as the test knows it.
    let prefixes = ctx.config.schema_prefixes();
    assert!(
        prefixes.len() > 10,
        "the schemas are registered: {prefixes:?}"
    );
    for prefix in &prefixes {
        if prefix == corlith_entity::config_translation::OVERLAY_PREFIX {
            continue;
        }
        let sample = format!("{prefix}sample");
        assert!(
            expected(&sample).is_some(),
            "V2: the test does not know documents `{prefix}`"
        );
        assert_eq!(
            actions::document_readers(&sample),
            expected(&sample),
            "V2: documents `{prefix}` are not classified with their records' readers"
        );
    }
    // Every translatable document the site holds, translated through the gate, is recorded
    // under an action of its original's readers.
    let mut walked = std::collections::BTreeSet::new();
    for (document, data) in ctx.config.list("").await.expect("documents") {
        let members = ctx.config.translatable(&document, &data);
        let Some(member) = members.first() else {
            continue;
        };
        let readers =
            expected(&document).unwrap_or_else(|| panic!("V2: `{document}` is of no known kind"));
        let action = actions::translation_update(&document);
        assert_eq!(action.readers(), readers, "V2: {document}");
        configuration::save(
            ctx,
            &Actor::testing_operator(),
            "fr",
            &document,
            // Each its own: two text formats may not share a label.
            texts(&[(&member.key, &format!("Traduit {document}"))]),
        )
        .await
        .unwrap_or_else(|error| panic!("{document}: {error}"));
        let recorded = audit_log(
            ctx,
            &AuditQuery {
                search: Some(overlay_document("fr", &document)),
                limit: 1,
                ..AuditQuery::default()
            },
        )
        .await
        .expect("log");
        let entry = recorded.entries.first().expect("recorded");
        assert_eq!(entry.action, action.name(), "{document}");
        assert_eq!(
            actions::readers_of(&entry.action, &entry.target),
            readers,
            "V2: {document}"
        );
        walked.insert(
            own.iter()
                .filter(|(prefix, _)| document.starts_with(prefix))
                .max_by_key(|(prefix, _)| prefix.len())
                .map(|(prefix, _)| *prefix)
                .expect("known"),
        );
    }
    // The kinds whose documents carry text, each walked at least once.
    for kind in [
        "system.site",
        "listing.",
        "stage_set.",
        "theme.placements",
        "menu.",
        "subtype.",
    ] {
        assert!(
            walked.contains(kind),
            "V2: no `{kind}` document was walked: {walked:?}"
        );
    }
    // A kind the table does not know fails closed.
    assert_eq!(
        actions::translation_update("unknown_kind.sample"),
        CONFIG_TRANSLATION_UNCLASSIFIED
    );
}

/// The names text formats are offered by follow the language of the request.
#[corlith_db::test]
async fn a_text_formats_label_is_offered_in_the_requests_language(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    configuration::save(
        ctx,
        &Actor::testing_operator(),
        "fr",
        "text.format.basic",
        texts(&[("label", "Essentiel")]),
    )
    .await
    .expect("translated");
    let principal = anonymous(ctx).await;
    let label = async || {
        ctx.text
            .choices(&principal)
            .await
            .expect("formats")
            .into_iter()
            .find(|choice| choice.name == "basic")
            .expect("basic")
            .label
    };
    let original = label().await;
    assert_ne!(original, "Essentiel");
    // A translator may write anything, so the format's own name follows (BS18).
    assert_eq!(in_language("fr", label()).await, "Essentiel (basic)");
    assert_eq!(in_language("en", label()).await, original);
}

/// Exploit (BS13): whoever may translate gives the format that keeps more the name of the one that
/// keeps little, and an author picks the wrong one.
#[corlith_db::test]
async fn a_text_format_does_not_get_the_name_of_another_by_translation(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let principal = anonymous(ctx).await;
    let choices = async || ctx.text.choices(&principal).await.expect("formats");
    let formats = choices().await;
    let basic = formats.iter().find(|choice| choice.name == "basic");
    let basic = basic.expect("basic").label.clone();
    let other = formats.iter().find(|choice| choice.name != "basic");
    let other = other.expect("another format").clone();
    let document = format!("text.format.{}", other.name);
    let operator = Actor::testing_operator();
    let translate = async |document: &str, code: &str, label: &str| {
        configuration::save(ctx, &operator, code, document, texts(&[("label", label)])).await
    };
    let refused = |result: Result<(), Error>| match result {
        Err(Error::Validation(errors)) => {
            let said = errors.get("texts.label").to_vec();
            assert!(said.iter().any(|text| text.contains("`basic`")), "{said:?}");
        }
        other => panic!("{other:?}"),
    };
    // The label it has in the site language, and the one it has in the translation's.
    refused(translate(&document, "fr", &format!(" {} ", basic.to_uppercase())).await);
    translate("text.format.basic", "fr", "Essentiel")
        .await
        .expect("a name of its own");
    refused(translate(&document, "fr", "ESSENTIEL").await);
    // What it is called in a third language is nobody's concern, and its own label is its own.
    translate(&document, "de", "Essentiel").await.expect("free");
    translate(&document, "fr", &other.label)
        .await
        .expect("its own");

    // Renamed afterwards, the two share a label all the same: a form tells them apart.
    let renamed = ctx.text.format("basic").await.expect("basic");
    let mut renamed = renamed.format().clone();
    renamed.label = "essentiel".to_owned();
    corlith_kernel::text::save_format(ctx, &operator, renamed)
        .await
        .expect("renamed");
    let shown = in_language("de", choices()).await;
    let label = |name: &str| {
        let found = shown.iter().find(|choice| choice.name == name);
        found.expect("offered").label.clone()
    };
    assert_eq!(label("basic"), "essentiel (basic)");
    assert_eq!(
        label(&other.name),
        format!("{} ({})", other.label, other.name)
    );
    let labels: std::collections::BTreeSet<_> = shown.iter().map(|choice| &choice.label).collect();
    assert_eq!(labels.len(), shown.len(), "{shown:?}");
    assert_eq!(in_language("en", choices()).await.len(), shown.len());
}
