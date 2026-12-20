//! Languages and translations, kernel side, on every backend: the languages as configuration
//! through the authority gate, translations as rows of their own held to every rule a save
//! meets, and what a visitor sees in a language. The adversarial tests come first.

use std::net::{IpAddr, Ipv4Addr};

use corlith_auth::{NewRole, NewUser, Principal, User};
use corlith_core::{Error, Identifier, Settings, handler_fn};
use corlith_db::Db;
use corlith_entity::{EntityQuery, FieldDefinition, Subtype};
use corlith_kernel::governance::{self, Actor, AuditQuery, audit_log};
use corlith_kernel::language::translation::{self, TranslationState};
use corlith_kernel::language::{self, Direction, LANGUAGES_ADMINISTER, Language, LanguageSettings};
use corlith_kernel::media::{MEDIA_UPLOAD, NewUpload};
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use corlith_media::{FileRecord, Visibility};
use serde_json::{Map, Value, json};

const PASSWORD: &str = "correct horse battery staple";
const CLIENT: IpAddr = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9));

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

fn site_settings(settings: &mut Settings) {
    settings.media = serde_json::from_value(json!({
        "upload": { "max_bytes": 64 * 1024, "allowed_types": ["image/png"] },
    }))
    .expect("media settings");
}

async fn app(db: Db) -> App {
    AppBuilder::testing(db)
        .settings(site_settings)
        .build()
        .await
        .expect("builds")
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
    settings
        .languages
        .push(language("fr", "Français", Direction::Ltr));
    settings
        .languages
        .push(language("de", "Deutsch", Direction::Ltr));
    settings
        .languages
        .push(language("ar", "العربية", Direction::Rtl));
    settings
}

async fn configure(ctx: &AppContext) {
    language::save_settings(ctx, &Actor::testing_operator(), languages())
        .await
        .expect("languages saved");
}

async fn role(ctx: &AppContext, name: &str, permissions: &[&str]) {
    governance::create_role(
        ctx,
        &Actor::testing_operator(),
        NewRole {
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

async fn anonymous(ctx: &AppContext) -> Principal {
    principal(ctx, None).await
}

/// `story`: per-language `body` (formatted text), `summary` and `photo` (image); shared `code`
/// and `related` (a reference).
async fn stories(ctx: &AppContext) -> Subtype {
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("story"), "Story")
                .with_field(
                    FieldDefinition::new(name("body"), "Body", name("formatted_text"))
                        .per_language(true),
                )
                .with_field(
                    FieldDefinition::new(name("summary"), "Summary", name("text"))
                        .per_language(true),
                )
                .with_field(
                    FieldDefinition::new(name("photo"), "Photo", name("image")).per_language(true),
                )
                .with_field(FieldDefinition::new(name("code"), "Code", name("text")))
                .with_field(
                    FieldDefinition::new(name("related"), "Related", name("entity_reference"))
                        .settings(json!({ "target_type": "content" })),
                ),
        )
        .await
        .expect("subtype")
}

/// Edits any story; writes basic text; uploads.
async fn editor(ctx: &AppContext, username: &str) -> Principal {
    if ctx.roles.get("editor").await.is_err() {
        role(
            ctx,
            "editor",
            &[
                "content.story.create",
                "content.story.edit_any",
                "content.story.delete_any",
                "content.view_published",
                "content.view_unpublished",
                "text.format.basic.use",
                "text.format.plain.use",
                "text.format.rich.use",
                MEDIA_UPLOAD,
            ],
        )
        .await;
    }
    principal(ctx, Some(&user(ctx, username, &["editor"]).await)).await
}

/// Translates any story into French only; sees published content; writes basic text.
async fn french_translator(ctx: &AppContext, username: &str) -> Principal {
    if ctx.roles.get("translator_fr").await.is_err() {
        role(
            ctx,
            "translator_fr",
            &[
                "content.story.translate_any",
                "language.fr.translate",
                "content.view_published",
                "text.format.basic.use",
            ],
        )
        .await;
    }
    principal(ctx, Some(&user(ctx, username, &["translator_fr"]).await)).await
}

fn fields(value: Value) -> Map<String, Value> {
    let Value::Object(map) = value else {
        panic!("fields must be an object")
    };
    map
}

fn edit(title: &str, published: bool, value: Value) -> EntityEdit {
    EntityEdit {
        title: title.to_owned(),
        published,
        fields: fields(value),
    }
}

fn refused_on<T: std::fmt::Debug>(result: &Result<T, Error>, field: &str) -> bool {
    matches!(result, Err(Error::Validation(errors)) if !errors.get(field).is_empty())
}

fn basic(text: &str) -> Value {
    json!({ "value": text, "format": "basic" })
}

/// A published English story by `who`.
async fn story(ctx: &AppContext, who: &Principal) -> corlith_entity::Entity {
    ctx.entity_access
        .create(
            who,
            name("content"),
            name("story"),
            edit(
                "Hello",
                true,
                json!({ "body": basic("<p>Hello</p>"), "summary": "Greeting", "code": "S-1" }),
            ),
        )
        .await
        .expect("story")
}

// -- the adversarial tests ------------------------------------------------------------------

/// A translator holds no edit right on the original: a shared value in a translation is
/// refused (no translation can carry one), and the original's shared values are unchanged.
#[corlith_db::test]
async fn a_translator_cannot_change_shared_fields(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    let author = editor(ctx, "author").await;
    let original = story(ctx, &author).await;
    let translator = french_translator(ctx, "tom").await;

    // Adding: a shared value in the submission refuses the save.
    let smuggled = translation::add(
        ctx,
        &translator,
        original.id,
        "fr",
        None,
        edit(
            "Bonjour",
            true,
            json!({ "body": basic("<p>Bonjour</p>"), "code": "HACKED" }),
        ),
    )
    .await;
    assert!(refused_on(&smuggled, "fields.code"), "{smuggled:?}");

    let added = translation::add(
        ctx,
        &translator,
        original.id,
        "fr",
        None,
        edit("Bonjour", true, json!({ "body": basic("<p>Bonjour</p>") })),
    )
    .await
    .expect("translated");
    assert_eq!(added.translation_of, Some(original.id));
    assert_eq!(added.language, "fr");
    assert_eq!(added.owner_id, original.owner_id);
    assert!(!added.fields.contains_key("code"));

    // Editing the translation: the same refusal; and the original stays out of reach.
    let changed = translation::save(
        ctx,
        &translator,
        added.id,
        added.revision_id,
        edit(
            "Bonjour",
            true,
            json!({ "body": basic("<p>Salut</p>"), "related": original.id }),
        ),
        false,
    )
    .await;
    assert!(refused_on(&changed, "fields.related"), "{changed:?}");
    let direct = ctx
        .entity_access
        .update(
            &translator,
            original.id,
            original.revision_id,
            edit("Hello", true, json!({ "code": "HACKED" })),
        )
        .await;
    assert!(matches!(direct, Err(Error::AccessDenied(_))), "{direct:?}");
    let stored = ctx.entities.get_raw(original.id).await.expect("original");
    assert_eq!(stored.fields["code"], json!("S-1"));
    assert_eq!(stored.revision_id, original.revision_id);
}

/// Translation rights are per language: a French translator cannot add, change or delete a
/// German translation, nor translate without the subtype's translate permission.
#[corlith_db::test]
async fn translation_rights_are_per_language(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    let author = editor(ctx, "author").await;
    let original = story(ctx, &author).await;
    let translator = french_translator(ctx, "tom").await;
    let german = translation::add(
        ctx,
        &author,
        original.id,
        "de",
        None,
        edit("Hallo", true, json!({ "summary": "Gruß" })),
    )
    .await
    .expect("the editor translates into any language");

    let refused = translation::add(
        ctx,
        &translator,
        original.id,
        "de",
        None,
        edit("Hallo", true, json!({})),
    )
    .await;
    assert!(
        matches!(refused, Err(Error::AccessDenied(_))),
        "{refused:?}"
    );
    let refused = translation::save(
        ctx,
        &translator,
        german.id,
        german.revision_id,
        edit("Hacked", true, json!({})),
        false,
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    assert!(
        ctx.entity_access
            .delete(&translator, german.id)
            .await
            .is_err()
    );

    // Without the subtype's translate permission, the language alone gives nothing.
    role(
        ctx,
        "fr_only",
        &["language.fr.translate", "content.view_published"],
    )
    .await;
    let bare = principal(ctx, Some(&user(ctx, "bare", &["fr_only"]).await)).await;
    let refused = translation::add(
        ctx,
        &bare,
        original.id,
        "fr",
        None,
        edit("X", true, json!({})),
    )
    .await;
    assert!(
        matches!(refused, Err(Error::AccessDenied(_))),
        "{refused:?}"
    );
    // The French translator may delete the French one.
    let french = translation::add(
        ctx,
        &translator,
        original.id,
        "fr",
        None,
        edit("Bonjour", false, json!({})),
    )
    .await
    .expect("translated");
    ctx.entity_access
        .delete(&translator, french.id)
        .await
        .expect("a translator deletes translations into their language");
    assert!(ctx.entities.get_raw(original.id).await.is_ok());
}

/// The author rules hold for translations exactly as for originals: the format permission,
/// the media writer rule and `hook_introduced` (no hook may introduce formatted text).
#[corlith_db::test]
async fn a_translation_is_no_way_around_the_author_rules(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    let author = editor(ctx, "author").await;
    let original = story(ctx, &author).await;
    let translator = french_translator(ctx, "tom").await;

    // Format permission: the translator may not write `rich`.
    let rich = translation::add(
        ctx,
        &translator,
        original.id,
        "fr",
        None,
        edit(
            "Bonjour",
            true,
            json!({ "body": { "value": "<p>x</p>", "format": "rich" } }),
        ),
    )
    .await;
    assert!(refused_on(&rich, "fields.body"), "{rich:?}");

    // Media writer rule: the author's file, attached by the translator (no upload right).
    let file: FileRecord = ctx
        .media
        .upload(
            ctx,
            &author,
            &Actor::principal(&author),
            Some(CLIENT),
            NewUpload {
                filename: "picture.png".to_owned(),
                declared_type: None,
                visibility: Visibility::Public,
            },
            png().as_slice(),
        )
        .await
        .expect("uploaded");
    let photo = translation::add(
        ctx,
        &translator,
        original.id,
        "fr",
        None,
        edit(
            "Bonjour",
            true,
            json!({ "photo": { "file_id": file.id, "alt": "Une photo" } }),
        ),
    )
    .await;
    assert!(refused_on(&photo, "fields.photo"), "{photo:?}");

    // `hook_introduced`: a before_save handler adding formatted text to a translation is refused.
    ctx.hooks.register(
        "entity.content.story.before_save",
        "probe",
        0,
        handler_fn(|mut payload: Value| async move {
            if payload
                .get("translation_of")
                .is_some_and(|value| !value.is_null())
            {
                payload["fields"]["body"] =
                    json!({ "value": "<p>injected</p>", "format": "basic" });
            }
            Ok(payload)
        }),
    );
    let injected = translation::add(
        ctx,
        &translator,
        original.id,
        "fr",
        None,
        edit("Bonjour", true, json!({ "summary": "Salut" })),
    )
    .await;
    assert!(refused_on(&injected, "fields.body"), "{injected:?}");
}

/// Field access holds for translations: a field hidden from the translator is neither taken
/// from their submission nor shown to them in the item's version.
#[corlith_db::test]
async fn field_access_applies_to_translations(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    ctx.hooks.register(
        "entity.content.view_fields",
        "probe",
        0,
        handler_fn(|payload: Value| async move {
            Ok(if payload["context"]["admin"] == json!(true) {
                json!({ "hidden": [] })
            } else {
                json!({ "hidden": ["summary"] })
            })
        }),
    );
    let root = principal(ctx, Some(&user(ctx, "root", &["administrator"]).await)).await;
    let original = story(ctx, &root).await;
    let translator = french_translator(ctx, "tom").await;
    let added = translation::add(
        ctx,
        &translator,
        original.id,
        "fr",
        None,
        edit("Bonjour", true, json!({ "summary": "SMUGGLED" })),
    )
    .await
    .expect("translated");
    assert!(
        !added.fields.contains_key("summary"),
        "a hidden field is not the translator's to set"
    );
}

/// A language content is written in cannot be removed (configuration and import alike);
/// configuration changes need `languages.administer` and are audited.
#[corlith_db::test]
async fn deleting_a_language_with_content_is_refused(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    let author = editor(ctx, "author").await;
    let original = story(ctx, &author).await;
    translation::add(
        ctx,
        &author,
        original.id,
        "de",
        None,
        edit("Hallo", true, json!({})),
    )
    .await
    .expect("translated");
    let mut without_german = languages();
    without_german
        .languages
        .retain(|language| language.code != "de");
    let refused =
        language::save_settings(ctx, &Actor::testing_operator(), without_german.clone()).await;
    assert!(refused_on(&refused, "languages"), "{refused:?}");
    // The import path refuses it too: the site's own export, without German.
    let dir = tempfile::tempdir().expect("dir");
    corlith_kernel::config_transfer::export_to_dir(ctx, &Actor::testing_operator(), dir.path())
        .await
        .expect("exported");
    std::fs::write(
        dir.path()
            .join(format!("{}.yml", language::SETTINGS_DOCUMENT)),
        serde_yaml_ng::to_string(&without_german).expect("yaml"),
    )
    .expect("written");
    let imported = governance::import_config(
        ctx,
        &Actor::testing_operator(),
        corlith_kernel::config_transfer::Documents::from_dir(dir.path()).expect("documents"),
        false,
    )
    .await;
    assert!(imported.is_err(), "{imported:?}");
    assert!(
        ctx.languages
            .settings()
            .await
            .expect("settings")
            .language("de")
            .is_some()
    );
    // Disabling it is allowed; removing an unused one too.
    let mut disabled = languages();
    for language in &mut disabled.languages {
        if language.code == "de" {
            language.enabled = false;
        }
    }
    disabled.languages.retain(|language| language.code != "ar");
    language::save_settings(ctx, &Actor::testing_operator(), disabled)
        .await
        .expect("disabled and removed");
    // An account without `languages.administer` is refused, and changes are audited.
    let someone = user(ctx, "someone", &[]).await;
    let refused = language::save_settings(ctx, &Actor::unattended(someone.id), languages()).await;
    assert!(
        matches!(refused, Err(Error::AccessDenied(_))),
        "{refused:?}"
    );
    let records = audit_log(
        ctx,
        &AuditQuery {
            action: Some(language::SETTINGS_UPDATE.name().to_owned()),
            limit: 50,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit");
    assert!(records.total >= 2, "{records:?}");
    let _ = LANGUAGES_ADMINISTER;
}

/// Prefixes may not take a route, codes must be BCP 47, the site language must be enabled.
#[corlith_db::test]
async fn language_settings_are_checked(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let mut admin_prefix = languages();
    admin_prefix.languages[1].prefix = Some("build".into());
    let refused = language::save_settings(ctx, &Actor::testing_operator(), admin_prefix).await;
    assert!(refused_on(&refused, "languages.1.prefix"), "{refused:?}");
    // Nor the theme files' mounts: no language prefix can shadow them.
    for mount in ["theme-assets", "theme-tokens"] {
        let mut theme_prefix = languages();
        theme_prefix.languages[1].prefix = Some(mount.into());
        let refused = language::save_settings(ctx, &Actor::testing_operator(), theme_prefix).await;
        assert!(
            refused_on(&refused, "languages.1.prefix"),
            "{mount}: {refused:?}"
        );
    }
    let mut bad_code = languages();
    bad_code.languages[1].code = "fr_FR".into();
    let refused = language::save_settings(ctx, &Actor::testing_operator(), bad_code).await;
    assert!(refused_on(&refused, "languages.1.code"), "{refused:?}");
    let mut unknown_default = languages();
    unknown_default.default = "xx".into();
    let refused = language::save_settings(ctx, &Actor::testing_operator(), unknown_default).await;
    assert!(refused_on(&refused, "default"), "{refused:?}");
    // The translate permissions follow the languages.
    configure(ctx).await;
    assert!(ctx.permissions.get("language.ar.translate").is_some());
}

/// Deleting an original deletes its translations (through `before_delete` each), and a
/// translation's reference to an item protects that item like any reference.
#[corlith_db::test]
async fn translations_go_with_their_original_and_keep_reference_integrity(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("note"), "Note").with_field(
                FieldDefinition::new(name("see"), "See", name("entity_reference"))
                    .per_language(true)
                    .settings(json!({ "target_type": "content" })),
            ),
        )
        .await
        .expect("subtype");
    stories(ctx).await;
    let author = editor(ctx, "author").await;
    role(
        ctx,
        "noter",
        &[
            "content.note.create",
            "content.note.edit_any",
            "content.note.delete_any",
        ],
    )
    .await;
    let noter = principal(ctx, Some(&user(ctx, "noter", &["editor", "noter"]).await)).await;
    let target = story(ctx, &author).await;
    let note = ctx
        .entity_access
        .create(
            &noter,
            name("content"),
            name("note"),
            edit("Note", true, json!({})),
        )
        .await
        .expect("note");
    let french = translation::add(
        ctx,
        &noter,
        note.id,
        "fr",
        None,
        edit("Note", true, json!({ "see": target.id })),
    )
    .await
    .expect("translated");
    let blocked = ctx.entity_access.delete(&author, target.id).await;
    assert!(matches!(blocked, Err(Error::Conflict(_))), "{blocked:?}");

    ctx.entity_access
        .delete(&noter, note.id)
        .await
        .expect("deleted with its translations");
    assert!(matches!(
        ctx.entities.get_raw(french.id).await,
        Err(Error::NotFound(_))
    ));
    assert!(
        translation::states(&ctx.db, note.id)
            .await
            .expect("states")
            .is_empty()
    );
    ctx.entity_access
        .delete(&author, target.id)
        .await
        .expect("no reference holds it any more");
}

/// What a visitor sees in a language: a published translation; else the original; an
/// unpublished translation never, nor anything of an unpublished original — its published
/// translations included (thirteenth review D1: a translation is shown only where its
/// original is).
#[corlith_db::test]
async fn visitors_see_only_versions_they_may_view(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    let author = editor(ctx, "author").await;
    let original = story(ctx, &author).await;
    let visitor = anonymous(ctx).await;
    let french = translation::add(
        ctx,
        &author,
        original.id,
        "fr",
        None,
        edit("Bonjour", false, json!({ "summary": "Salut" })),
    )
    .await
    .expect("translated");
    let stored = ctx.entities.get_raw(original.id).await.expect("original");
    // Unpublished: the visitor falls back to the original.
    let shown = translation::shown(ctx, &visitor, &stored, Some("fr"))
        .await
        .expect("shown")
        .expect("visible");
    assert_eq!(
        (shown.title.as_str(), shown.language.as_str()),
        ("Hello", "en")
    );
    // The editor sees the French one, completed with the shared values under the item's id.
    let shown = translation::shown(ctx, &author, &stored, Some("fr"))
        .await
        .expect("shown")
        .expect("visible");
    assert_eq!(shown.title, "Bonjour");
    assert_eq!(shown.id, original.id);
    assert_eq!(shown.fields["code"], json!("S-1"));
    assert_eq!(shown.fields["summary"], json!("Salut"));

    // Published translation, unpublished original.
    let french = translation::save(
        ctx,
        &author,
        french.id,
        french.revision_id,
        edit("Bonjour", true, json!({ "summary": "Salut" })),
        false,
    )
    .await
    .expect("published");
    let original = ctx
        .entity_access
        .update(
            &author,
            original.id,
            stored.revision_id,
            edit(
                "Hello",
                false,
                json!({ "body": basic("<p>Hello</p>"), "summary": "Greeting", "code": "S-1" }),
            ),
        )
        .await
        .expect("unpublished");
    assert!(
        translation::shown(ctx, &visitor, &original, Some("fr"))
            .await
            .expect("shown")
            .is_none(),
        "a published translation of an unpublished original is not shown"
    );
    assert!(
        translation::shown(ctx, &visitor, &original, Some("en"))
            .await
            .expect("shown")
            .is_none(),
        "the unpublished original is not shown"
    );
    assert!(
        translation::shown(ctx, &visitor, &original, Some("de"))
            .await
            .expect("shown")
            .is_none(),
        "German falls back to the original, which is unpublished"
    );
    // A translation's own row is never a listing item.
    let listed = ctx
        .entity_access
        .query(&author, EntityQuery::new(name("content")))
        .await
        .expect("listing");
    assert!(listed.items.iter().all(|item| item.id != french.id));
    // Published again; a fallback order configured for German reaches French first.
    let original = ctx
        .entity_access
        .update(
            &author,
            original.id,
            original.revision_id,
            edit(
                "Hello",
                true,
                json!({ "body": basic("<p>Hello</p>"), "summary": "Greeting", "code": "S-1" }),
            ),
        )
        .await
        .expect("published");
    let shown = translation::shown(ctx, &visitor, &original, Some("fr"))
        .await
        .expect("shown")
        .expect("visible in French");
    assert_eq!(shown.title, "Bonjour");
    let mut fallback = languages();
    fallback.fallback.insert("de".into(), vec!["fr".into()]);
    language::save_settings(ctx, &Actor::testing_operator(), fallback)
        .await
        .expect("fallback");
    let shown = translation::shown(ctx, &visitor, &original, Some("de"))
        .await
        .expect("shown")
        .expect("French for German readers");
    assert_eq!(shown.language, "fr");
}

/// A translation is outdated once the original's translated part changes (not its shared
/// values), and current again when a translator saves it.
#[corlith_db::test]
async fn translations_follow_the_original(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx).await;
    stories(ctx).await;
    let author = editor(ctx, "author").await;
    let original = story(ctx, &author).await;
    let french = translation::add(
        ctx,
        &author,
        original.id,
        "fr",
        None,
        edit("Bonjour", true, json!({ "summary": "Salut" })),
    )
    .await
    .expect("translated");
    let state = |states: Vec<TranslationState>| states.into_iter().next().expect("one state");
    let first = state(
        translation::states(&ctx.db, original.id)
            .await
            .expect("states"),
    );
    assert!(!first.outdated);
    assert_eq!(first.source_language, "en");

    let shared_only = ctx
        .entity_access
        .update(
            &author,
            original.id,
            original.revision_id,
            edit(
                "Hello",
                true,
                json!({ "body": basic("<p>Hello</p>"), "summary": "Greeting", "code": "S-2" }),
            ),
        )
        .await
        .expect("saved");
    assert!(
        !state(
            translation::states(&ctx.db, original.id)
                .await
                .expect("states")
        )
        .outdated
    );
    ctx.entity_access
        .update(
            &author,
            original.id,
            shared_only.revision_id,
            edit(
                "Hello again",
                true,
                json!({ "body": basic("<p>Hello</p>"), "summary": "Greeting", "code": "S-2" }),
            ),
        )
        .await
        .expect("saved");
    assert!(
        state(
            translation::states(&ctx.db, original.id)
                .await
                .expect("states")
        )
        .outdated
    );
    translation::save(
        ctx,
        &author,
        french.id,
        french.revision_id,
        edit("Re-bonjour", true, json!({ "summary": "Salut" })),
        false,
    )
    .await
    .expect("saved");
    assert!(
        !state(
            translation::states(&ctx.db, original.id)
                .await
                .expect("states")
        )
        .outdated
    );
    // A second translation into the same language is refused, as is the original's language.
    let twice = translation::add(
        ctx,
        &author,
        original.id,
        "fr",
        None,
        edit("X", true, json!({})),
    )
    .await;
    assert!(refused_on(&twice, "language"), "{twice:?}");
    let same = translation::add(
        ctx,
        &author,
        original.id,
        "en",
        None,
        edit("X", true, json!({})),
    )
    .await;
    assert!(refused_on(&same, "language"), "{same:?}");
    // New items are written in the site language.
    assert_eq!(original.language, "en");
}

// -- images ----------------------------------------------------------------------------------

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffff_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&u32::try_from(data.len()).expect("small").to_be_bytes());
    let mut typed = kind.to_vec();
    typed.extend_from_slice(data);
    out.extend_from_slice(&typed);
    out.extend_from_slice(&crc32(&typed).to_be_bytes());
}

/// A grey RGB PNG of 2 × 2.
fn png() -> Vec<u8> {
    use std::io::Write;
    let mut raw = Vec::new();
    for _ in 0..2 {
        raw.push(0);
        raw.extend(std::iter::repeat_n(0x80_u8, 6));
    }
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    zlib.write_all(&raw).expect("compressed");
    let idat = zlib.finish().expect("compressed");
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&2_u32.to_be_bytes());
    ihdr.extend_from_slice(&2_u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}
