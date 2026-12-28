//! Undo from the audit log (ARCHITECTURE "The approval inbox and undo"), on every backend: each
//! kind of change that is undone, that an undo is the change by hand — its permission, its step-up,
//! its record — and never runs over what somebody changed since.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;

use corlith_auth::{NewRole, NewUser, User, UserStatus};
use corlith_core::{Error, Identifier, Permission, Result};
use corlith_db::Db;
use corlith_db::sea_query::{Order, Query};
use corlith_display::{EntryForm, Presentation};
use corlith_entity::{FieldDefinition, Subtype};
use corlith_kernel::cards::{self, CardSettings, Pages};
use corlith_kernel::config_transfer;
use corlith_kernel::design::site::{self, SiteStyles};
use corlith_kernel::display::{self, Kind};
use corlith_kernel::films::{self, Films, Service};
use corlith_kernel::governance::undo::{self, Undo};
use corlith_kernel::governance::{self, Actor, AuditEntry, AuditQuery, Bearer, Origin, Source};
use corlith_kernel::language::{self, Direction, Language, LanguageSettings, configuration};
use corlith_kernel::renditions::{self, Change};
use corlith_kernel::themes::placements;
use corlith_kernel::tools::{Flags, Front, Invoker, OperatorKey};
use corlith_kernel::{
    App, AppBuilder, AppContext, EntityEdit, Module, editorial, listings, paths, search,
};
use corlith_media::rendition::{ImageRendition, Operation};
use corlith_paths::menu::{LinkTarget, MenuLink};
use corlith_search::SearchSettings;
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";

/// Declares who reads the audit log, as the administration module does.
struct AuditLog;

impl Module for AuditLog {
    fn name(&self) -> &'static str {
        "audit_log"
    }

    fn version(&self) -> &'static str {
        "1.0.0"
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &["system"]
    }

    fn permissions(&self) -> Vec<Permission> {
        vec![Permission::new("audit_log", "audit.view", "Audit log")]
    }
}

async fn app(db: Db) -> App {
    AppBuilder::testing(db)
        .module(AuditLog)
        .build()
        .await
        .expect("builds")
}

fn operator() -> Invoker {
    Invoker::operator(&OperatorKey::testing())
}

async fn role(ctx: &AppContext, role: &str, permissions: &[&str]) {
    let authorized = corlith_auth::testing::authorized();
    ctx.roles
        .create(
            &authorized,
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
        .set_permissions(&authorized, role, permissions.iter().copied())
        .await
        .expect("grants");
}

async fn user(ctx: &AppContext, username: &str, roles: &[&str]) -> User {
    let authorized = corlith_auth::testing::authorized();
    let user = ctx
        .users
        .create(
            &authorized,
            NewUser::new(username, format!("{username}@example.com"), PASSWORD),
        )
        .await
        .expect("user");
    ctx.users
        .assign_roles(&authorized, user.id, roles.iter().copied())
        .await
        .expect("roles");
    user
}

async fn session(ctx: &AppContext, user: &User, stepped_up: bool) -> Invoker {
    let principal = ctx
        .access
        .principal_for(Some(user.id))
        .await
        .expect("principal");
    let actor = Actor::for_request(
        &principal,
        Origin::testing(Bearer::Session, stepped_up).with_session("0123456789abcdef".to_owned()),
        Source::Admin,
    );
    Invoker::of(principal, actor, Front::Api)
}

/// The newest record of `action`.
async fn last(ctx: &AppContext, action: &str) -> AuditEntry {
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("the records of content");
    let query = AuditQuery {
        action: Some(action.to_owned()),
        limit: 1,
        ..AuditQuery::default()
    };
    governance::audit_log(ctx, &query)
        .await
        .expect("log")
        .entries
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("no record of {action}"))
}

async fn undone(ctx: &AppContext, by: &Invoker, action: &str) -> Result<Undo> {
    let record = last(ctx, action).await;
    let done = undo::undo(ctx, by, record.id).await;
    if done.is_ok() {
        let named = last(ctx, "audit.undo").await;
        assert_eq!(
            named.summary,
            json!({ "undoes": record.id, "action": action }),
            "the undo names what it undid"
        );
    }
    done
}

fn rendition(named: &str, width: u32) -> ImageRendition {
    ImageRendition::new(
        Identifier::new(named).expect("identifier"),
        vec![Operation::Scale {
            width: Some(width),
            height: None,
            upscale: false,
        }],
    )
}

fn conflict<T>(result: &Result<T>) -> bool {
    matches!(result, Err(Error::Conflict(_)))
}

fn link(path: &str) -> MenuLink {
    MenuLink {
        id: "one".to_owned(),
        title: "One".to_owned(),
        target: LinkTarget::Path {
            path: path.to_owned(),
        },
        position: 0,
        enabled: true,
        children: Vec::new(),
    }
}

async fn held(ctx: &AppContext, role: &str) -> Vec<String> {
    let mut held = ctx.roles.permissions_of(role).await.expect("grants");
    held.sort();
    held
}

/// Grants: taken back, and the undo undone in its turn.
#[corlith_db::test]
async fn grants_are_undone_and_redone(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let by = operator();
    role(ctx, "helper", &["admin.access"]).await;
    governance::change_grants(
        ctx,
        by.actor(),
        "helper",
        &["user.administer".to_owned()],
        &["admin.access".to_owned()],
        true,
    )
    .await
    .expect("changed");
    undone(ctx, &by, "role.grants").await.expect("undone");
    assert_eq!(held(ctx, "helper").await, ["admin.access"]);
    undone(ctx, &by, "role.grants").await.expect("redone");
    assert_eq!(held(ctx, "helper").await, ["user.administer"]);
}

/// Exploit: an undo is a way round the gate. It takes the step-up, a person, the audit log's own
/// permission, and all the change by hand takes: nobody gives through it what they could not.
#[corlith_db::test]
async fn an_undo_raises_nobodys_rights_without_the_gate(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "helper", &["user.administer"]).await;
    // Of the operator's own: `user.administer` is taken from the role.
    governance::change_grants(
        ctx,
        &Actor::testing_operator(),
        "helper",
        &[],
        &["user.administer".to_owned()],
        true,
    )
    .await
    .expect("changed");
    let record = last(ctx, "role.grants").await;

    role(ctx, "auditor", &["admin.access", "audit.view"]).await;
    role(
        ctx,
        "granter",
        &["admin.access", "audit.view", "role.administer"],
    )
    .await;
    let vic = user(ctx, "vic", &["auditor"]).await;
    let gil = user(ctx, "gil", &["granter"]).await;
    let nil = user(ctx, "nil", &["helper"]).await;
    let root = user(ctx, "root", &["administrator"]).await;
    let refused = [
        ("no audit.view", session(ctx, &nil, true).await),
        ("no role.administer", session(ctx, &vic, true).await),
        ("lacks what it would give", session(ctx, &gil, true).await),
        ("no step-up", session(ctx, &root, false).await),
    ];
    let looked = undo::look(ctx, &refused[0].1, record.id).await;
    assert!(
        matches!(looked, Err(Error::AccessDenied(_))),
        "the log is not everybody's: {looked:?}"
    );
    for (why, by) in refused {
        let result = undo::undo(ctx, &by, record.id).await;
        assert!(result.is_err() && !conflict(&result), "{why}: {result:?}");
        assert!(held(ctx, "helper").await.is_empty(), "{why}");
    }
    let principal = ctx
        .access
        .principal_for(Some(root.id))
        .await
        .expect("principal");
    for origin in [
        Origin::testing(Bearer::Token, true),
        Origin::testing(Bearer::Session, true).testing_agent(Uuid::now_v7()),
    ] {
        let actor = Actor::for_request(&principal, origin, Source::Api);
        let token = Invoker::of(principal.clone(), actor, Front::Api);
        let result = undo::undo(ctx, &token, record.id).await;
        assert!(
            matches!(result, Err(Error::AccessDenied(_))),
            "a token: {result:?}"
        );
    }
    let root = session(ctx, &root, true).await;
    undo::undo(ctx, &root, record.id).await.expect("undone");
    assert_eq!(held(ctx, "helper").await, ["user.administer"]);
}

/// An account's status, and that an account changed since is left alone.
#[corlith_db::test]
async fn a_status_is_undone_only_while_it_stands(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let by = operator();
    let bob = user(ctx, "bob", &[]).await;
    let status = |status| governance::set_user_status(ctx, by.actor(), bob.id, status);
    status(UserStatus::Blocked).await.expect("blocked");
    let blocked = last(ctx, "user.status").await;
    undone(ctx, &by, "user.status").await.expect("undone");
    let now = ctx.users.get(bob.id).await.expect("bob");
    assert_eq!(now.status, UserStatus::Active);
    let again = undo::undo(ctx, &by, blocked.id).await;
    assert!(conflict(&again), "once: {again:?}");
    let looked = undo::look(ctx, &by, blocked.id).await.expect("read");
    assert!(looked.possible && !looked.ready(), "{looked:?}");
}

/// A menu — a stored document — changed, made and deleted; and never over a later change.
#[corlith_db::test]
async fn a_menu_is_put_back_unless_it_changed_since(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let by = operator();
    let save =
        |path: &'static str| paths::save_menu(ctx, by.actor(), "extra", "Extra", vec![link(path)]);
    paths::create_menu(ctx, by.actor(), "extra", "Extra")
        .await
        .expect("made");
    save("/a").await.expect("saved");
    save("/b").await.expect("saved");
    let second = last(ctx, "menu.update").await;
    let looked = undo::look(ctx, &by, second.id).await.expect("read");
    assert!(looked.ready());
    assert_eq!(looked.now["links"][0]["target"]["path"], "/b");
    assert_eq!(looked.then["links"][0]["target"]["path"], "/a");
    undone(ctx, &by, "menu.update").await.expect("undone");
    let menu = ctx.paths.menu("extra").await.expect("menu");
    assert_eq!(menu.links, [link("/a")]);

    // Changed since the record: nothing is run over.
    save("/c").await.expect("saved");
    let refused = undo::undo(ctx, &by, second.id).await;
    assert!(conflict(&refused), "{refused:?}");
    let menu = ctx.paths.menu("extra").await.expect("menu");
    assert_eq!(menu.links, [link("/c")]);

    paths::delete_menu(ctx, by.actor(), "extra")
        .await
        .expect("deleted");
    undone(ctx, &by, "menu.delete").await.expect("undone");
    let menu = ctx.paths.menu("extra").await.expect("back");
    assert_eq!(menu.links, [link("/c")]);
    // Put back, it is recorded as made; undoing that deletes it.
    undone(ctx, &by, "menu.create").await.expect("undone");
    assert!(ctx.paths.menu("extra").await.is_err());
}

/// What was deleted comes back with its translations, each as far as the person undoing it may
/// write it; what stays out is told, before and after, and goes into no record as restored.
#[corlith_db::test]
async fn translations_come_back_with_what_they_translate(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let by = operator();
    let mut languages = LanguageSettings::default();
    for (code, name) in [("fr", "Français"), ("de", "Deutsch")] {
        languages.languages.push(Language {
            code: code.into(),
            name: name.into(),
            direction: Direction::Ltr,
            enabled: true,
            prefix: None,
            domain: None,
        });
    }
    language::save_settings(ctx, by.actor(), languages.clone())
        .await
        .expect("languages");
    paths::create_menu(ctx, by.actor(), "extra", "Extra")
        .await
        .expect("made");
    for (code, label) in [("fr", "Plus"), ("de", "Mehr")] {
        let texts = BTreeMap::from([("label".to_owned(), label.to_owned())]);
        configuration::save(ctx, by.actor(), code, "menu.extra", texts)
            .await
            .expect("translated");
    }
    let overlay = async |code: &str| {
        let name = format!("config_translation.{code}.menu.extra");
        ctx.config.get(&name).await.expect("read")
    };
    let (french, german) = (overlay("fr").await, overlay("de").await);
    assert!(french.is_some() && german.is_some());

    // Somebody who administers menus and may translate into French alone.
    let french_permission = configuration::permission("fr");
    role(
        ctx,
        "keeper",
        &["audit.view", "menus.administer", &french_permission],
    )
    .await;
    let ada = user(ctx, "ada", &["keeper"]).await;
    let ada = session(ctx, &ada, true).await;
    paths::delete_menu(ctx, by.actor(), "extra")
        .await
        .expect("deleted");
    assert!(overlay("fr").await.is_none() && overlay("de").await.is_none());
    let record = last(ctx, "menu.delete").await;
    let looked = undo::look(ctx, &ada, record.id).await.expect("read");
    assert_eq!(looked.translations, ["fr"]);
    assert_eq!(looked.left.len(), 1, "{:?}", looked.left);
    assert!(looked.left[0].contains("de"), "{:?}", looked.left);
    let done = undone(ctx, &ada, "menu.delete").await.expect("undone");
    assert_eq!(
        (done.translations, done.left),
        (looked.translations, looked.left)
    );
    assert_eq!(overlay("fr").await, french);
    assert_eq!(overlay("de").await, None);
    let made = last(ctx, "menu.create").await;
    assert_eq!(
        made.summary["translations"],
        json!({ "config_translation.fr.menu.extra": french })
    );
    assert_eq!(
        made.summary["translations_left"],
        json!(["config_translation.de.menu.extra"])
    );

    // One that is there again since is not written over.
    paths::delete_menu(ctx, by.actor(), "extra")
        .await
        .expect("deleted");
    let mut since = french.clone().expect("a translation");
    since["texts"]["label"] = json!("Autrement");
    ctx.config
        .set("config_translation.fr.menu.extra", &since)
        .await
        .expect("written");
    let done = undone(ctx, &by, "menu.delete").await.expect("undone");
    assert_eq!(done.translations, Vec::<String>::new());
    assert_eq!(done.left.len(), 1, "{:?}", done.left);
    assert_eq!(overlay("fr").await, Some(since));
    let texts = BTreeMap::from([("label".to_owned(), "Plus".to_owned())]);
    configuration::save(ctx, by.actor(), "fr", "menu.extra", texts)
        .await
        .expect("translated");

    // A language the site no longer has stays out for everybody, and nothing else is held up.
    let german_texts = BTreeMap::from([("label".to_owned(), "Mehr".to_owned())]);
    configuration::save(ctx, by.actor(), "de", "menu.extra", german_texts)
        .await
        .expect("translated");
    paths::delete_menu(ctx, by.actor(), "extra")
        .await
        .expect("deleted");
    languages.languages.retain(|language| language.code != "de");
    language::save_settings(ctx, by.actor(), languages)
        .await
        .expect("languages");
    let done = undone(ctx, &by, "menu.delete").await.expect("undone");
    assert_eq!(done.translations, ["fr"]);
    assert_eq!(done.left.len(), 1, "{:?}", done.left);
    assert_eq!(overlay("fr").await, french);
    assert_eq!(overlay("de").await, None);
}

/// Exploit: the record of a deletion is read by the readers of the document's records. Where the
/// translations' own records have others, it names their languages and holds none of their text,
/// and undoing it says that they stay out (eighty-first review BV1).
#[corlith_db::test]
async fn a_record_holds_no_translation_its_readers_may_not_read(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let by = operator();
    let ident = |value: &str| Identifier::new(value).expect("identifier");
    let note = Subtype::new(ident("content"), ident("note"), "Note");
    ctx.entity_access
        .create_subtype(by.actor(), note)
        .await
        .expect("subtype");
    let pattern = |alias: &'static str| {
        paths::save_pattern(ctx, by.actor(), "content", "note", alias, "", "")
    };
    pattern("/notes/[title]").await.expect("saved");
    let query = AuditQuery {
        action: Some("paths.pattern.update".to_owned()),
        ..AuditQuery::default()
    };
    let log = governance::audit_log(ctx, &query).await.expect("log");
    let document = log.entries[0].target.clone();
    let overlay = format!("config_translation.pt_br.{document}");
    let text = json!({ "texts": { "title": "Segredo" }, "of": {} });
    ctx.config.set(&overlay, &text).await.expect("stored");
    pattern("").await.expect("deleted");
    assert_eq!(ctx.config.get(&overlay).await.expect("read"), None);
    let record = last(ctx, "paths.pattern.update").await;
    let summary = record.summary.to_string();
    assert!(!summary.contains("Segredo"), "{summary}");
    assert_eq!(record.summary["translations_unrecorded"], json!(["pt_br"]));
    let looked = undo::look(ctx, &by, record.id).await.expect("read");
    let done = undone(ctx, &by, "paths.pattern.update")
        .await
        .expect("undone");
    for told in [&looked, &done] {
        assert!(told.translations.is_empty(), "{:?}", told.translations);
        assert_eq!(told.left.len(), 1, "{:?}", told.left);
        assert!(told.left[0].contains("pt-br"), "{:?}", told.left);
    }
    assert!(ctx.config.get(&document).await.expect("read").is_some());
    assert_eq!(ctx.config.get(&overlay).await.expect("read"), None);
}

/// A publication, through the item's own checks, while the item is as it was published.
#[corlith_db::test]
async fn a_publication_is_undone_until_the_item_is_saved_again(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let by = operator();
    let name = |value: &str| Identifier::new(value).expect("identifier");
    ctx.entity_access
        .create_subtype(
            by.actor(),
            Subtype::new(name("content"), name("note"), "Note").with_field(FieldDefinition::new(
                name("body"),
                "Body",
                name("text"),
            )),
        )
        .await
        .expect("subtype");
    let run = |tool: &'static str, input: Value| {
        let by = operator();
        async move {
            corlith_kernel::tools::run(
                ctx,
                &by,
                tool,
                input,
                Flags {
                    confirmed: true,
                    dry_run: false,
                },
            )
            .await
            .unwrap_or_else(|error| panic!("{tool}: {error}"))
        }
    };
    let note = ctx
        .entity_access
        .create(
            by.principal(),
            name("content"),
            name("note"),
            EntityEdit {
                title: "Note".to_owned(),
                published: false,
                fields: serde_json::Map::new(),
            },
        )
        .await
        .expect("made");
    let input = json!({ "type": "note", "id": note.id });
    run("content.publish", input.clone()).await;
    let published = last(ctx, "content.publish").await;
    let root = user(ctx, "root", &["administrator"]).await;
    let plain = session(ctx, &root, false).await;
    let refused = undo::undo(ctx, &plain, published.id).await;
    assert!(refused.is_err(), "an undo always takes the step-up");
    let still = ctx.entities.get_raw(note.id).await.expect("note");
    assert!(still.status);
    undone(ctx, &by, "content.publish").await.expect("undone");
    let now = ctx.entities.get_raw(note.id).await.expect("note");
    assert!(!now.status);
    let revision = ctx
        .entities
        .get_revision(now.revision_id)
        .await
        .expect("revision");
    assert!(
        format!("{revision:?}").contains(&published.id.to_string()),
        "the revision names the record"
    );
    let again = undo::undo(ctx, &by, published.id).await;
    assert!(conflict(&again), "{again:?}");
}

/// What cannot be undone says why, and nothing happens.
#[corlith_db::test]
async fn what_cannot_be_undone_says_why(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let by = operator();
    let bob = user(ctx, "bob", &[]).await;
    governance::delete_user(ctx, by.actor(), bob.id)
        .await
        .expect("deleted");
    let record = last(ctx, "user.delete").await;
    let looked = undo::look(ctx, &by, record.id).await.expect("read");
    assert!(!looked.possible);
    assert!(looked.problem.is_some());
    assert!(undo::undo(ctx, &by, record.id).await.is_err());
    assert!(undo::undo(ctx, &by, Uuid::now_v7()).await.is_err());
    // A document that no form saves whole is not taken for one of them.
    assert_eq!(looked.now, Value::Null);
}

/// Exploit: a job that acts for an administrator — nobody is there, and the step-up is not asked
/// of it — undoes what the audit log holds.
#[corlith_db::test]
async fn nobody_unattended_undoes_anything(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "helper", &["admin.access"]).await;
    governance::change_grants(
        ctx,
        &Actor::testing_operator(),
        "helper",
        &[],
        &["admin.access".to_owned()],
        true,
    )
    .await
    .expect("changed");
    let record = last(ctx, "role.grants").await;
    let root = user(ctx, "root", &["administrator"]).await;
    let principal = ctx
        .access
        .principal_for(Some(root.id))
        .await
        .expect("principal");
    let absent = Invoker::of(principal, Actor::unattended(root.id), Front::Api);
    let refused = undo::undo(ctx, &absent, record.id).await;
    assert!(
        matches!(refused, Err(Error::AccessDenied(_))),
        "{refused:?}"
    );
    assert!(held(ctx, "helper").await.is_empty());
}

// ---------------------------------------------------------------------------------------
// Every kind of stored document (seventy-fifth review BP6)

/// Every configuration document and every path a document claims, as stored.
async fn everything(ctx: &AppContext, db: &Db) -> Value {
    let claims: Vec<(String, String, bool, bool)> = db
        .fetch_all(
            &Query::select()
                .columns(["owner", "path", "parameter", "feed"])
                .from("path_claims")
                .order_by("path", Order::Asc)
                .to_owned(),
        )
        .await
        .expect("claims");
    json!({
        "documents": ctx.config.list("").await.expect("documents"),
        "claims": claims,
    })
}

/// A change made by hand, and the action its record is written under.
type ByHand<'a> = (&'static str, Pin<Box<dyn Future<Output = Result<()>> + 'a>>);

/// Each kind of document the audit log says can be undone, changed by hand: the undo leaves exactly
/// what was there, and undoing the undo exactly what the change made. A kind that is not here is
/// not to be in the table of `governance::undo`.
#[corlith_db::test]
#[allow(clippy::too_many_lines)]
async fn every_kind_of_document_is_put_back_exactly(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    let operator = operator();
    let by = operator.actor();
    let ident = |value: &str| Identifier::new(value).expect("identifier");
    let subtype =
        ctx.entity_access
            .create_subtype(
                by,
                Subtype::new(ident("content"), ident("note"), "Note")
                    .with_field(FieldDefinition::new(ident("body"), "Body", ident("text"))),
            )
            .await
            .expect("subtype");
    let mut languages = LanguageSettings::default();
    languages.languages.push(Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    let mut renamed = languages.clone();
    renamed.languages[1].name = "French".into();
    let listing = |label: &str, path: &str| -> corlith_listing::Listing {
        serde_json::from_value(json!({
            "name": "news", "label": label, "entity_type": "content", "subtypes": ["note"],
            "page": { "path": path, "title": label },
        }))
        .expect("a listing")
    };
    let placed = |text: &str| {
        serde_json::from_value(json!({ "placements": [
            { "id": "hello", "zone": "footer", "title": text, "piece": { "kind": "text", "text": text } },
        ]}))
        .expect("placements")
    };
    let stages = |label: &str| -> corlith_kernel::stages::StageSet {
        serde_json::from_value(json!({
            "name": "editorial", "label": label,
            "stages": [
                { "name": "draft", "label": "Draft" },
                { "name": "published", "label": "Published", "live": true },
            ],
            "start": "draft",
            "moves": [{ "name": "publish", "label": "Publish", "from": ["draft"], "to": "published" }],
            "subtypes": [],
        }))
        .expect("a stage set")
    };
    let form = |label: &str| {
        let mut form = EntryForm::default_for(&subtype, &ident("quick"));
        form.label = label.to_owned();
        form
    };
    let shown = |label: &str| {
        let mut shown =
            Presentation::default_for(&subtype, &ident("brief"), ctx.display.registry());
        shown.label = label.to_owned();
        shown
    };
    let translate = |original: &'static str, key: &'static str, text: &'static str| {
        let texts = BTreeMap::from([(key.to_owned(), text.to_owned())]);
        configuration::save(ctx, by, "fr", original, texts)
    };
    let zone = |zone: &str| editorial::Settings {
        time_zone: zone.to_owned(),
    };
    let cards = |pages| CardSettings {
        pages,
        ..CardSettings::default()
    };
    let search = |page_size| SearchSettings {
        page_size,
        ..SearchSettings::default()
    };
    let addresses = |redirects_per_item| corlith_paths::PathSettings {
        redirects_per_item,
        ..corlith_paths::PathSettings::default()
    };
    let styles = |hex: &str| -> SiteStyles {
        serde_json::from_value(json!({
            "version": 1,
            "colours": [{ "name": "brand", "title": "Brand", "colour": { "hex": hex } }],
        }))
        .expect("the site's styles")
    };
    let services = |all: &[Service]| Films {
        services: all.iter().copied().collect(),
    };
    // Each change once where nothing was stored and once over what was.
    let changes: Vec<ByHand<'_>> = vec![
        (
            "language.settings.update",
            Box::pin(async { language::save_settings(ctx, by, languages).await.map(drop) }),
        ),
        (
            "language.settings.update",
            Box::pin(async { language::save_settings(ctx, by, renamed).await.map(drop) }),
        ),
        (
            "card.settings.update",
            Box::pin(async {
                cards::save_settings(ctx, by, cards(Pages::Authors))
                    .await
                    .map(drop)
            }),
        ),
        (
            "card.settings.update",
            Box::pin(async {
                cards::save_settings(ctx, by, cards(Pages::Chosen))
                    .await
                    .map(drop)
            }),
        ),
        (
            "editorial.settings.update",
            Box::pin(async {
                editorial::save_settings(ctx, by, zone("Europe/Berlin"))
                    .await
                    .map(drop)
            }),
        ),
        (
            "editorial.settings.update",
            Box::pin(async {
                editorial::save_settings(ctx, by, zone("Europe/Paris"))
                    .await
                    .map(drop)
            }),
        ),
        (
            "search.settings.update",
            Box::pin(async { search::save_settings(ctx, by, search(7)).await.map(drop) }),
        ),
        (
            "search.settings.update",
            Box::pin(async { search::save_settings(ctx, by, search(8)).await.map(drop) }),
        ),
        (
            "theme.placements.update",
            Box::pin(async { placements::save(ctx, by, placed("One")).await.map(drop) }),
        ),
        (
            "theme.placements.update",
            Box::pin(async { placements::save(ctx, by, placed("Two")).await.map(drop) }),
        ),
        (
            "theme.placements.translation.update",
            Box::pin(translate(
                "theme.placements",
                "placements.hello.title",
                "Un",
            )),
        ),
        (
            "theme.placements.translation.update",
            Box::pin(translate(
                "theme.placements",
                "placements.hello.title",
                "Deux",
            )),
        ),
        (
            "design.site.update",
            Box::pin(async {
                site::save(ctx, by, SiteStyles::default(), styles("#123456"))
                    .await
                    .map(drop)
            }),
        ),
        (
            "design.site.update",
            Box::pin(async {
                site::save(ctx, by, styles("#123456"), styles("#654321"))
                    .await
                    .map(drop)
            }),
        ),
        (
            "media.films.update",
            Box::pin(async { films::save(ctx, by, &services(&[Service::Youtube])).await }),
        ),
        (
            "media.films.update",
            Box::pin(async { films::save(ctx, by, &services(&Service::ALL)).await }),
        ),
        (
            "media.renditions.update",
            Box::pin(renditions::change(
                ctx,
                by,
                Change::Add(rendition("card", 320)),
            )),
        ),
        (
            "media.renditions.update",
            Box::pin(renditions::change(
                ctx,
                by,
                Change::Replace(rendition("card", 640)),
            )),
        ),
        (
            "listing.update",
            Box::pin(async {
                listings::save(ctx, by, listing("News", "/news"), true)
                    .await
                    .map(drop)
            }),
        ),
        (
            "listing.update",
            Box::pin(async {
                listings::save(ctx, by, listing("Latest", "/latest"), false)
                    .await
                    .map(drop)
            }),
        ),
        (
            "config.translation.update",
            Box::pin(translate("listing.news", "label", "Nouvelles")),
        ),
        (
            "config.translation.update",
            Box::pin(translate("listing.news", "label", "Actualités")),
        ),
        (
            "listing.delete",
            Box::pin(listings::delete(ctx, by, "news")),
        ),
        (
            "display.presentation.update",
            Box::pin(async {
                display::save_presentation(ctx, by, shown("Brief"))
                    .await
                    .map(drop)
            }),
        ),
        (
            "display.presentation.update",
            Box::pin(async {
                display::save_presentation(ctx, by, shown("Short"))
                    .await
                    .map(drop)
            }),
        ),
        (
            "display.presentation.reset",
            Box::pin(display::reset_document(
                ctx,
                by,
                Kind::Presentation,
                &subtype,
                "brief",
            )),
        ),
        (
            "display.entry_form.update",
            Box::pin(async {
                display::save_entry_form(ctx, by, form("Quick"))
                    .await
                    .map(drop)
            }),
        ),
        (
            "display.entry_form.update",
            Box::pin(async {
                display::save_entry_form(ctx, by, form("Fast"))
                    .await
                    .map(drop)
            }),
        ),
        (
            "display.entry_form.reset",
            Box::pin(display::reset_document(
                ctx,
                by,
                Kind::EntryForm,
                &subtype,
                "quick",
            )),
        ),
        (
            "stage_set.update",
            Box::pin(async {
                corlith_kernel::stages::config::save(ctx, by, stages("Editorial"), true)
                    .await
                    .map(drop)
            }),
        ),
        (
            "stage_set.update",
            Box::pin(async {
                corlith_kernel::stages::config::save(ctx, by, stages("Review"), false)
                    .await
                    .map(drop)
            }),
        ),
        (
            "stage_set.delete",
            Box::pin(corlith_kernel::stages::config::delete(ctx, by, "editorial")),
        ),
        (
            "paths.pattern.update",
            Box::pin(async {
                paths::save_pattern(ctx, by, "content", "note", "/notes/[title]", "", "")
                    .await
                    .map(drop)
            }),
        ),
        (
            "paths.pattern.update",
            Box::pin(async {
                paths::save_pattern(ctx, by, "content", "note", "/n/[title]", "", "")
                    .await
                    .map(drop)
            }),
        ),
        (
            "paths.pattern.update",
            Box::pin(async {
                paths::save_pattern(ctx, by, "content", "note", "", "", "")
                    .await
                    .map(drop)
            }),
        ),
        (
            "paths.settings.update",
            Box::pin(async { paths::save_settings(ctx, by, addresses(3)).await.map(drop) }),
        ),
        (
            "paths.settings.update",
            Box::pin(async { paths::save_settings(ctx, by, addresses(4)).await.map(drop) }),
        ),
        (
            "menu.create",
            Box::pin(async {
                paths::create_menu(ctx, by, "extra", "Extra")
                    .await
                    .map(drop)
            }),
        ),
        (
            "menu.update",
            Box::pin(async {
                paths::save_menu(ctx, by, "extra", "Extra", vec![link("/a")])
                    .await
                    .map(drop)
            }),
        ),
        (
            "menu.translation.update",
            Box::pin(translate("menu.extra", "label", "Plus")),
        ),
        (
            "menu.translation.update",
            Box::pin(translate("menu.extra", "label", "Encore")),
        ),
        (
            "menu.delete",
            Box::pin(paths::delete_menu(ctx, by, "extra")),
        ),
    ];
    let mut tried = BTreeSet::from(["theme.settings.update", "menu.install"]);
    let mut failed = Vec::new();
    for (action, change) in changes {
        let was = everything(ctx, &db).await;
        change
            .await
            .unwrap_or_else(|error| panic!("{action}: {error}"));
        let made = everything(ctx, &db).await;
        assert_ne!(was, made, "{action}: changed");
        let record = last(ctx, action).await;
        if let Err(error) = undo::undo(ctx, &operator, record.id).await {
            // Every kind is tried: one that does not hold is not the only one, perhaps.
            failed.push(format!("{action}: {error}"));
            continue;
        }
        assert_eq!(everything(ctx, &db).await, was, "{action}: undone");
        let query = AuditQuery {
            limit: 20,
            ..AuditQuery::default()
        };
        let undoing = governance::audit_log(ctx, &query)
            .await
            .expect("log")
            .entries
            .into_iter()
            .find(|entry| entry.target == record.target && entry.id != record.id)
            .unwrap_or_else(|| panic!("{action}: the undo's own record"));
        undo::undo(ctx, &operator, undoing.id)
            .await
            .unwrap_or_else(|error| panic!("{action}, again: {error}"));
        assert_eq!(everything(ctx, &db).await, made, "{action}: redone");
        tried.insert(action);
    }
    assert!(failed.is_empty(), "{failed:#?}");
    // The theme's settings take a theme: `corlith-admin`'s `themes` tests try them.
    let named = undo::document_actions().collect::<BTreeSet<_>>();
    assert_eq!(tried, named, "every kind is tried here");

    // A built-in menu, as the installation made it.
    let installed = last(ctx, "menu.install").await;
    let was = everything(ctx, &db).await;
    undone(ctx, &operator, "menu.install")
        .await
        .expect("undone");
    assert!(
        ctx.config
            .get(&installed.target)
            .await
            .expect("read")
            .is_none()
    );
    undone(ctx, &operator, "menu.delete").await.expect("redone");
    assert_eq!(everything(ctx, &db).await, was);
}

/// An import and an undo check the presentations they store while they hold the authority gate,
/// which on SQLite is the one write lock. Nothing in there may fill the shared cache: each fill
/// would wait for the lock until it gives up, about half a minute (the checks once asked the
/// image renditions through the cache).
#[corlith_db::test]
async fn an_import_and_an_undo_of_a_presentation_do_not_wait_for_themselves(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let operator = operator();
    let by = operator.actor();
    let ident = |value: &str| Identifier::new(value).expect("identifier");
    let subtype = ctx
        .entity_access
        .create_subtype(by, Subtype::new(ident("content"), ident("note"), "Note"))
        .await
        .expect("subtype");
    let mut shown = Presentation::default_for(&subtype, &ident("brief"), ctx.display.registry());
    let name = shown.document_name();
    let limit = std::time::Duration::from_secs(10);
    let label =
        async || ctx.config.get(&name).await.expect("read").expect("there")["label"].clone();

    display::save_presentation(ctx, by, shown.clone())
        .await
        .expect("saved");
    let before = label().await;
    let mut documents =
        config_transfer::export_documents_within(ctx, &governance::Authority::Full, true)
            .await
            .expect("exported");
    shown.label = "Imported".to_owned();
    documents.insert(name.clone(), json!(shown));
    let documents = config_transfer::Documents::from_values(documents).expect("documents");
    let imported =
        tokio::time::timeout(limit, governance::import_config(ctx, by, documents, false))
            .await
            .expect("the import waited for a lock it holds");
    assert_eq!(
        imported.expect("imported").updated,
        std::slice::from_ref(&name)
    );
    assert_eq!(label().await, json!("Imported"));

    shown.label = "By hand".to_owned();
    display::save_presentation(ctx, by, shown)
        .await
        .expect("saved");
    let action = "display.presentation.update";
    tokio::time::timeout(limit, undone(ctx, &operator, action))
        .await
        .expect("the undo waited for a lock it holds")
        .expect("undone");
    assert_eq!(label().await, json!("Imported"));
    assert_ne!(before, json!("Imported"));
}
