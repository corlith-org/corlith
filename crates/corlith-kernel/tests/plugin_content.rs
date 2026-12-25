//! Content of packages (interface 0.3) through a real guest, `examples/plugins/scribe`: what a
//! person's rights and a package's grant each refuse of the other (`as_visitor`), from where a
//! person's rights cannot be used at all, declared content types, orders, dates, translations,
//! preview links and who may view what.

use std::collections::BTreeSet;
use std::sync::Arc;

use corlith_auth::{NewRole, NewUser, User, UserStatus};
use corlith_cache::{Clock, ManualClock};
use corlith_db::Db;
use corlith_entity::{EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::plugins::{disable, save_text_format, uninstall};
use corlith_kernel::governance::{Actor, set_user_status};
use corlith_kernel::language::{self, Direction, Language, LanguageSettings};
use corlith_kernel::plugin_content::{dates, preview};
use corlith_kernel::stages::{self, StageSet};
use corlith_kernel::{App, AppContext};
use corlith_plugin::testing::{example_guest, examples_dir};
use corlith_plugin::{Package, PluginPrincipal, PluginRequest};
use serde_json::{Value, json};
use uuid::Uuid;

mod common_clerk;
use common_clerk::{app, app_with, id, install_and_enable};

/// The scribe as plugin `name`.
fn scribe(name: &str, version: &str, adjust: impl Fn(String) -> String) -> Vec<u8> {
    let manifest = std::fs::read_to_string(examples_dir().join("scribe/plugin.toml"))
        .expect("manifest")
        .replace("id = \"scribe\"", &format!("id = \"{name}\""))
        .replace("plugin.scribe.", &format!("plugin.{name}."))
        .replace("version = \"1.0.0\"", &format!("version = \"{version}\""));
    let wasm = example_guest("scribe").unwrap_or_else(|error| panic!("{error}"));
    Package::new(adjust(manifest).into_bytes(), wasm)
        .expect("a package")
        .to_archive()
        .expect("packs")
}

async fn hire(ctx: &AppContext, name: &str) {
    install_and_enable(ctx, name, &scribe(name, "1.0.0", |manifest| manifest)).await;
}

async fn send(
    ctx: &AppContext,
    name: &str,
    who: Option<&User>,
    method: &str,
    call: &Value,
) -> Value {
    let request = PluginRequest {
        method: method.into(),
        path: if method == "GET" { "look" } else { "call" }.into(),
        body: call.to_string().into_bytes(),
        principal: PluginPrincipal {
            user_id: who.map(|user| user.id.to_string()),
            permissions: BTreeSet::from([format!("plugin.{name}.call")]),
        },
        ..PluginRequest::default()
    };
    let response = ctx.plugins.handle_request(&id(name), request).await;
    serde_json::from_slice(&response.expect("answers").body).expect("JSON")
}

async fn tell(ctx: &AppContext, name: &str, who: Option<&User>, call: Value) -> Value {
    send(ctx, name, who, "POST", &call).await
}

/// [`tell`] the scribe, for a call that must succeed.
async fn done(ctx: &AppContext, who: Option<&User>, call: Value) -> Value {
    let mut answer = tell(ctx, "scribe", who, call.clone()).await;
    assert!(answer.get("error").is_none(), "{call}: {answer}");
    answer["ok"].take()
}

/// [`tell`] the scribe, for a call that must be refused; the code.
async fn refused(ctx: &AppContext, who: Option<&User>, call: Value) -> String {
    let answer = tell(ctx, "scribe", who, call.clone()).await;
    let code = answer["error"].as_str();
    code.unwrap_or_else(|| panic!("{call} was not refused: {answer}"))
        .to_owned()
}

async fn person(ctx: &AppContext, name: &str, permissions: &[&str]) -> User {
    let by = corlith_auth::testing::authorized();
    let role = NewRole {
        name: format!("{name}_role"),
        label: name.to_owned(),
        ..NewRole::default()
    };
    let role = ctx.roles.create(&by, role).await.expect("role").name;
    ctx.roles
        .set_permissions(&by, &role, permissions.iter().copied())
        .await
        .expect("grants");
    let new = NewUser::new(
        name,
        format!("{name}@example.com"),
        "correct horse battery staple",
    );
    let user = ctx.users.create(&by, new).await.expect("user");
    ctx.users
        .assign_roles(&by, user.id, [role.as_str()])
        .await
        .expect("roles");
    user
}

const EDITOR: [&str; 5] = [
    "admin.access",
    "content.story.create",
    "content.story.edit_any",
    "content.view_published",
    "content.view_unpublished",
];

/// `story` (a text, a formatted text and a private file), and the scribe.
async fn site(ctx: &AppContext) {
    let story = Subtype::new(id("content"), id("story"), "Story")
        .with_field(FieldDefinition::new(id("summary"), "Summary", id("text")))
        .with_field(FieldDefinition::new(id("weight"), "Weight", id("integer")))
        .with_field(FieldDefinition::new(
            id("body"),
            "Body",
            id("formatted_text"),
        ))
        .with_field(FieldDefinition::new(id("picture"), "Picture", id("file")));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), story)
        .await
        .expect("subtype");
    hire(ctx, "scribe").await;
}

async fn story(ctx: &AppContext, title: &str, published: bool, owner: Option<Uuid>) -> Uuid {
    let data = EntityData::new(title).published(published).owner(owner);
    let new = NewEntity::new(id("content"), id("story"), data);
    let made = ctx.entities.create(new, RevisionMeta::default()).await;
    made.expect("a story").id
}

fn save(id: Option<Uuid>, more: Value) -> Value {
    let mut item = json!({ "as_visitor": true });
    match id {
        Some(id) => item["id"] = json!(id),
        None => item["subtype"] = json!("story"),
    }
    for (key, value) in more.as_object().expect("an object") {
        item[key] = value.clone();
    }
    json!({ "do": "save", "item": item })
}

// -- in a person's name ---------------------------------------------------------------------

/// The person's rights hold where the package's own are wider.
#[corlith_db::test]
async fn attack_a_package_gains_nothing_a_person_may_not_do(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let reader = person(ctx, "rita", &["content.view_published"]).await;
    let (draft, shown) = (
        story(ctx, "Draft", false, None).await,
        story(ctx, "Shown", true, None).await,
    );
    let asked = json!({ "as_visitor": true });

    // Its own name reads the draft; hers does not.
    let own = done(
        ctx,
        Some(&reader),
        json!({"do": "get", "id": draft, "options": {}}),
    )
    .await;
    assert_eq!(own["title"], "Draft");
    let hers = done(
        ctx,
        Some(&reader),
        json!({"do": "get", "id": draft, "options": asked}),
    )
    .await;
    assert_eq!(hers, Value::Null);
    let list = done(ctx, Some(&reader), json!({"do": "query", "query": asked})).await;
    assert_eq!(list["items"].as_array().map(Vec::len), Some(1), "{list}");
    assert_eq!(list["items"][0]["title"], "Shown");
    // Nor does she write, order or delete.
    for call in [
        save(None, json!({ "title": "Mine" })),
        save(Some(shown), json!({ "title": "Mine" })),
        json!({"do": "delete", "id": shown, "options": asked}),
        json!({"do": "translate", "id": shown, "translation": {"as_visitor": true, "language": "en", "title": "x"}}),
        json!({"do": "order", "order": {"as_visitor": true, "list": "top", "positions": {shown.to_string(): 1}}}),
    ] {
        let code = refused(ctx, Some(&reader), call).await;
        assert!(
            ["capability_denied", "not_found"].contains(&code.as_str()),
            "{code}"
        );
    }
    assert_eq!(
        ctx.entities
            .get_raw(shown)
            .await
            .expect("still there")
            .title,
        "Shown"
    );
}

/// The package's grant holds where the person's rights are wider.
#[corlith_db::test]
async fn attack_a_person_lends_a_package_no_more_than_it_was_granted(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let package = scribe("weak", "1.0.0", |manifest| {
        manifest
            .replace("\"entity:write:content\", \"content:dates\", ", "")
            .replace("\"translations:publish\", ", "")
            .replace("\"event\"", "\"weak_event\"")
            .replace("/events/", "/weak/")
    });
    install_and_enable(ctx, "weak", &package).await;
    let admin = person(ctx, "root", &["admin.access"]).await;
    let by = corlith_auth::testing::authorized();
    ctx.users
        .assign_roles(&by, admin.id, ["administrator"])
        .await
        .expect("all rights");
    let shown = story(ctx, "Shown", true, None).await;
    for call in [
        save(Some(shown), json!({ "title": "Changed" })),
        json!({"do": "delete", "id": shown, "options": {"as_visitor": true}}),
    ] {
        let answer = tell(ctx, "weak", Some(&admin), call).await;
        assert_eq!(answer["error"], "capability_denied", "{answer}");
    }
    assert_eq!(
        ctx.entities.get_raw(shown).await.expect("there").title,
        "Shown"
    );
}

/// Nobody's request, a request that only looks, and a job have no person to act as.
#[corlith_db::test]
async fn attack_a_persons_rights_are_only_there_for_their_own_request(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let editor = person(ctx, "eddie", &EDITOR).await;
    let mine = story(ctx, "Mine", true, None).await;
    let write = save(Some(mine), json!({ "title": "Changed" }));
    assert_eq!(refused(ctx, None, write.clone()).await, "capability_denied");

    // Kept while the person was there, and used without them.
    done(ctx, Some(&editor), json!({"do": "keep", "call": write})).await;
    let looked = send(ctx, "scribe", Some(&editor), "GET", &json!({})).await;
    assert_eq!(looked["error"], "capability_denied", "{looked}");
    done(ctx, Some(&editor), json!({"do": "later"})).await;
    let runner = InlineRunner::new(ctx.jobs.jobs().clone());
    runner.run_queue("packages").await.expect("runs");
    let kept = done(ctx, Some(&editor), json!({"do": "kept"})).await;
    assert_eq!(kept["error"], "capability_denied", "{kept}");
    assert_eq!(
        ctx.entities.get_raw(mine).await.expect("there").title,
        "Mine"
    );

    // An account that was blocked while its session was still open.
    set_user_status(
        ctx,
        &Actor::testing_operator(),
        editor.id,
        UserStatus::Blocked,
    )
    .await
    .expect("blocked");
    assert_eq!(
        refused(ctx, Some(&editor), write).await,
        "capability_denied"
    );
}

/// What a person saves through a package is theirs and names the package.
#[corlith_db::test]
async fn a_revision_names_the_person_and_the_package(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let editor = person(ctx, "eddie", &EDITOR).await;
    let made = done(
        ctx,
        Some(&editor),
        save(
            None,
            json!({ "title": "New", "fields": { "summary": "Short" } }),
        ),
    )
    .await;
    let item = Uuid::parse_str(made["id"].as_str().expect("an id")).expect("a uuid");
    let changed = save(
        Some(item),
        json!({ "title": "Newer", "revision": made["revision_id"] }),
    );
    done(ctx, Some(&editor), changed.clone()).await;
    // The revision it was based on is no longer the latest.
    assert_eq!(refused(ctx, Some(&editor), changed).await, "conflict");
    let raw = ctx.entities.get_raw(item).await.expect("saved");
    assert_eq!(
        (raw.title.as_str(), raw.owner_id),
        ("Newer", Some(editor.id))
    );
    assert_eq!(raw.fields["summary"], "Short");
    let revision = ctx
        .entities
        .get_revision(raw.revision_id)
        .await
        .expect("a revision");
    assert_eq!(revision.author_id, Some(editor.id));
    assert!(revision.log.contains("scribe"), "{}", revision.log);
    // Its own save has no author.
    let own = json!({"do": "save", "item": {"id": item, "title": "Its own"}});
    done(ctx, Some(&editor), own).await;
    let raw = ctx.entities.get_raw(item).await.expect("saved");
    let revision = ctx
        .entities
        .get_revision(raw.revision_id)
        .await
        .expect("a revision");
    assert_eq!(revision.author_id, None);
}

/// Formats are the person's, and a package's own text is held to the one chosen for it.
#[corlith_db::test]
async fn attack_no_text_format_beyond_the_persons_or_the_chosen_one(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    // `basic` is everyone's who is signed in; no other format is hers.
    let writer = person(ctx, "wanda", &EDITOR).await;
    let text = |format: Option<&str>| {
        let body = match format {
            Some(format) => json!({ "text": "<p>Hello</p>", "format": format }),
            None => json!({ "text": "<p>Hello</p>" }),
        };
        json!({ "title": "T", "texts": { "body": body } })
    };
    // No format hides among the plain values.
    let hidden = json!({ "title": "T", "fields": { "body": { "value": "x", "format": "full" } } });
    assert_eq!(
        refused(ctx, Some(&writer), save(None, hidden)).await,
        "invalid"
    );
    done(ctx, Some(&writer), save(None, text(Some("basic")))).await;
    let picked = done(ctx, Some(&writer), save(None, text(None))).await;
    assert_eq!(picked["fields"]["body"]["format"], "basic");
    for format in ctx.text.formats().await.expect("formats") {
        let name = format.format().name.to_string();
        if name != "basic" && name != "plain" {
            let call = save(None, text(Some(&name)));
            let answer = tell(ctx, "scribe", Some(&writer), call).await;
            assert!(answer["error"].is_string(), "{name}: {answer}");
        }
    }
    // For its own text it names none: that is an administrator's choice.
    let mut own = save(None, text(Some("full")));
    own["item"]["as_visitor"] = json!(false);
    assert_eq!(refused(ctx, None, own).await, "invalid");
    // An administrator may choose another, and has it back to the default when they undo it.
    let operator = Actor::testing_operator();
    let chosen = |format: Option<&'static str>| {
        let operator = &operator;
        async move { save_text_format(ctx, operator, None, &id("scribe"), format).await }
    };
    assert!(chosen(Some("no_such_format")).await.is_err());
    chosen(Some("plain")).await.expect("chosen");
    let mut own = save(None, text(None));
    own["item"]["as_visitor"] = json!(false);
    let written = done(ctx, None, own.clone()).await;
    assert_eq!(written["fields"]["body"]["format"], "plain");
    chosen(None).await.expect("undone");
    let written = done(ctx, None, own).await;
    assert_eq!(written["fields"]["body"]["format"], "basic");
}

async fn review(ctx: &AppContext) {
    let set: StageSet = serde_json::from_value(json!({
        "name": "editorial", "label": "Editorial",
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "in_review", "label": "In review" },
            { "name": "published", "label": "Published", "live": true }
        ],
        "start": "draft",
        "moves": [
            { "name": "submit", "label": "Submit", "from": ["draft"], "to": "in_review" },
            { "name": "publish", "label": "Publish", "from": ["in_review"], "to": "published" }
        ],
        "subtypes": ["story"]
    }))
    .expect("set");
    stages::config::save(ctx, &Actor::testing_operator(), set, true)
        .await
        .expect("stage set");
}

/// Neither a person without the move nor the package itself publishes past the review.
#[corlith_db::test]
async fn attack_no_stage_is_skipped(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    review(ctx).await;
    let mut may_submit = EDITOR.to_vec();
    may_submit.push("stage_move.editorial.submit");
    let writer = person(ctx, "wanda", &may_submit).await;
    let made = done(ctx, Some(&writer), save(None, json!({ "title": "News" }))).await;
    let item = Uuid::parse_str(made["id"].as_str().expect("an id")).expect("a uuid");
    let to = |stage: &str| save(Some(item), json!({ "stage": stage }));
    assert_eq!(
        refused(ctx, Some(&writer), to("published")).await,
        "capability_denied"
    );
    let own = |stage: &str| json!({"do": "save", "item": {"id": item, "stage": stage}});
    assert_eq!(
        refused(ctx, None, own("in_review")).await,
        "capability_denied"
    );
    done(ctx, Some(&writer), to("in_review")).await;
    assert_eq!(
        refused(ctx, Some(&writer), to("published")).await,
        "capability_denied"
    );
    for status in [
        save(Some(item), json!({ "status": true })),
        json!({"do": "save", "item": {"id": item, "status": true}}),
    ] {
        assert_eq!(refused(ctx, Some(&writer), status).await, "invalid");
    }
    let raw = ctx.entities.get_raw(item).await.expect("there");
    assert!(!raw.status);
    let found = |stage: &str| json!({"do": "query", "query": {"stage": stage}});
    let page = done(ctx, None, found("in_review")).await;
    assert_eq!(page["items"].as_array().map(Vec::len), Some(1));
    let page = done(ctx, None, found("draft")).await;
    assert_eq!(page["items"].as_array().map(Vec::len), Some(0));
}

/// A person learns nothing by filtering that they could not read.
#[corlith_db::test]
async fn attack_a_filter_tells_a_person_nothing_hidden(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let reader = person(ctx, "rita", &["content.view_published"]).await;
    let writer = person(ctx, "wanda", &EDITOR).await;
    story(ctx, "Hers", true, Some(writer.id)).await;
    let by = |author: Uuid| json!({"do": "query", "query": {"as_visitor": true, "author": author}});
    assert_eq!(
        refused(ctx, Some(&reader), by(writer.id)).await,
        "capability_denied"
    );
    let list = done(
        ctx,
        Some(&reader),
        json!({"do": "query", "query": {"as_visitor": true}}),
    )
    .await;
    assert_eq!(list["items"][0]["owner_id"], Value::Null);
    assert_eq!(
        done(ctx, Some(&writer), by(writer.id)).await["items"][0]["title"],
        "Hers"
    );
}

#[corlith_db::test]
async fn can_view_answers_for_the_visitor_and_not_for_the_package(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let editor = person(ctx, "eddie", &EDITOR).await;
    let draft = story(ctx, "Draft", false, None).await;
    let shown = story(ctx, "Shown", true, None).await;
    let items: Vec<Value> = [draft, shown, Uuid::now_v7()]
        .iter()
        .map(|id| json!({ "entity_type": "content", "id": id }))
        .collect();
    let ask = json!({ "do": "viewable", "items": items });
    let count = |answer: Value| answer.as_array().map(Vec::len);
    assert_eq!(count(done(ctx, None, ask.clone()).await), Some(1));
    assert_eq!(count(done(ctx, Some(&editor), ask).await), Some(2));
}

/// Have the scribe's job do `call`, and return its answer.
async fn in_a_job(ctx: &AppContext, call: Value) -> Value {
    done(ctx, None, json!({"do": "keep", "call": call})).await;
    done(ctx, None, json!({"do": "later"})).await;
    let runner = InlineRunner::new(ctx.jobs.jobs().clone());
    runner.run_queue("packages").await.expect("runs");
    done(ctx, None, json!({"do": "kept"})).await
}

/// Jobs ask for one account: what it may see, by the core's own rules, and nothing that tells a
/// hidden item from one that is not there or an account that is blocked from one that is gone.
#[corlith_db::test]
async fn attack_a_job_learns_of_an_account_only_what_it_may_see(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let editor = person(ctx, "eddie", &EDITOR).await;
    let reader = person(ctx, "rita", &["content.view_published"]).await;
    let chief = person(ctx, "carla", &["admin.access", "user.view"]).await;
    let names_only = person(ctx, "nils", &["user.view"]).await;
    let draft = story(ctx, "Draft", false, None).await;
    let shown = story(ctx, "Shown", true, None).await;
    let items: Vec<Value> = [draft, shown, Uuid::now_v7()]
        .iter()
        .map(|id| json!({ "entity_type": "content", "id": id }))
        .collect();
    let ask = |what: &str, who: &str| json!({"do": what, "account": who, "items": items});
    let seen = |answer: &Value| -> Vec<String> {
        let items = answer["ok"]
            .as_array()
            .unwrap_or_else(|| panic!("{answer}"));
        items
            .iter()
            .map(|item| item["id"].as_str().expect("id").to_owned())
            .collect()
    };
    let (both, one) = (
        vec![draft.to_string(), shown.to_string()],
        vec![shown.to_string()],
    );
    let nothing: Vec<String> = Vec::new();
    let (eddie, rita) = (editor.id.to_string(), reader.id.to_string());
    for (what, who, sees) in [
        ("sees", &eddie, &both),
        ("sees_latest", &eddie, &both),
        ("sees", &rita, &one),
        ("sees_latest", &rita, &nothing),
        ("sees", &Uuid::now_v7().to_string(), &nothing),
        ("sees", &"anonymous".to_owned(), &nothing),
    ] {
        assert_eq!(
            seen(&in_a_job(ctx, ask(what, who)).await),
            *sees,
            "{what} {who}"
        );
    }
    // No request asks about somebody, not even about whoever makes it.
    for who in [&eddie, &rita] {
        let code = refused(ctx, Some(&editor), ask("sees", who)).await;
        assert_eq!(code, "capability_denied");
    }

    // Names: only for who may see accounts, both rights together.
    let name = |reader: &User| json!({"do": "name", "account": eddie, "reader": reader.id});
    assert_eq!(in_a_job(ctx, name(&chief)).await["ok"], "eddie");
    for other in [&reader, &editor, &names_only] {
        assert_eq!(in_a_job(ctx, name(other)).await["ok"], Value::Null);
    }
    let mine = json!({"do": "name", "account": eddie});
    assert_eq!(done(ctx, Some(&chief), mine.clone()).await, "eddie");
    assert_eq!(done(ctx, Some(&reader), mine).await, Value::Null);
    let through = refused(ctx, Some(&reader), name(&chief)).await;
    assert_eq!(through, "capability_denied");
    let gone = json!({"do": "name", "account": Uuid::now_v7(), "reader": chief.id});
    assert_eq!(in_a_job(ctx, gone).await["ok"], Value::Null);

    let operator = Actor::testing_operator();
    for blocked in [&editor, &chief] {
        set_user_status(ctx, &operator, blocked.id, UserStatus::Blocked)
            .await
            .expect("blocked");
    }
    assert_eq!(seen(&in_a_job(ctx, ask("sees", &eddie)).await), nothing);
    assert_eq!(in_a_job(ctx, name(&chief)).await["ok"], Value::Null);
}

#[corlith_db::test]
async fn a_file_is_saved_only_by_who_may_upload(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let editor = person(ctx, "eddie", &EDITOR).await;
    let mut may = EDITOR.to_vec();
    may.push("media.upload");
    let uploader = person(ctx, "uma", &may).await;
    let call = json!({"do": "picture", "file": {"name": "note.txt", "alt": "A note", "private": true},
        "bytes": b"hello there".to_vec()});
    assert_eq!(
        refused(ctx, Some(&editor), call.clone()).await,
        "capability_denied"
    );
    assert_eq!(refused(ctx, None, call.clone()).await, "capability_denied");
    let saved = done(ctx, Some(&uploader), call).await;
    let file = Uuid::parse_str(saved["id"].as_str().expect("an id")).expect("a uuid");
    let file = ctx.media.files().get(file).await.expect("kept");
    assert_eq!(file.owner_id, Some(uploader.id));
}

// -- in its own name ------------------------------------------------------------------------

#[corlith_db::test]
async fn declared_types_are_made_once_and_stay_when_the_package_goes(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let event = ctx.subtypes.get(&id("content"), &id("event")).await;
    let event = event.expect("made");
    assert_eq!((event.label.as_str(), event.fields.len()), ("Event", 2));
    let made = json!({"do": "save", "item": {"subtype": "event", "title": "Fair",
        "fields": {"starts": "2030-01-01T10:00:00Z"}}});
    done(ctx, None, made).await;

    // Another package's type of that name is the site's by now, and stays as it is.
    let other = scribe("rival", "1.0.0", |manifest| {
        manifest.replace("label = \"Event\"", "label = \"Taken\"")
    });
    install_and_enable(ctx, "rival", &other).await;
    let event = ctx.subtypes.get(&id("content"), &id("event")).await;
    assert_eq!(event.expect("there").label, "Event");

    let operator = Actor::testing_operator();
    disable(ctx, &operator, None, &id("scribe"), None)
        .await
        .expect("disables");
    uninstall(ctx, &operator, None, &id("scribe"), None)
        .await
        .expect("uninstalls");
    let event = ctx.subtypes.get(&id("content"), &id("event")).await;
    assert_eq!(event.expect("kept").fields.len(), 2);
}

#[corlith_db::test]
async fn an_order_and_the_filters_of_a_query(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    hire(ctx, "rival").await;
    let mut ids = Vec::new();
    for (title, weight) in [("Ada", 3), ("Ben", 1), ("Cy", 2), ("Dot", 9)] {
        let item = json!({"subtype": "story", "title": title, "status": title != "Dot",
            "fields": {"weight": weight}});
        ids.push(done(ctx, None, json!({"do": "save", "item": item})).await["id"].clone());
    }
    let at = |n: usize| ids[n].as_str().expect("an id").to_owned();
    let order = json!({"list": "top", "positions": {at(2): 1, at(1): 2}});
    done(ctx, None, json!({"do": "order", "order": order})).await;
    let titles = |page: &Value| -> Vec<String> {
        let items = page["items"].as_array().expect("items").iter();
        items
            .map(|item| item["title"].as_str().unwrap_or_default().to_owned())
            .collect()
    };
    let by_place = json!({"order": {"by": "position", "list": "top"}, "limit": 3});
    let query = |query: &Value| json!({"do": "query", "query": query});
    let first = done(ctx, None, query(&by_place)).await;
    assert_eq!(titles(&first), ["Cy", "Ben", "Ada"]);
    let mut next = by_place.clone();
    next["cursor"] = first["next"].clone();
    let rest = done(ctx, None, query(&next)).await;
    assert_eq!(
        (titles(&rest), &rest["next"]),
        (vec!["Dot".to_owned()], &Value::Null)
    );
    // Another package's list of that name is another list.
    let answer = tell(ctx, "rival", None, query(&by_place)).await;
    assert_eq!(titles(&answer["ok"]), ["Ada", "Ben", "Cy"]);

    for (asked, found) in [
        (
            json!({"fields": [{"field": "weight", "op": "gte", "value": 3}],
                "order": {"by": "title"}}),
            vec!["Ada", "Dot"],
        ),
        (
            json!({"fields": [{"field": "weight", "op": "lt", "value": 3}],
                "order": {"by": "field", "field": "weight"}, "descending": true}),
            vec!["Cy", "Ben"],
        ),
        (json!({"status": false}), vec!["Dot"]),
        (json!({"title_contains": "en"}), vec!["Ben"]),
        (json!({"created": {"to": "2001-01-01T00:00:00Z"}}), vec![]),
        (json!({"subtypes": ["event"]}), vec![]),
    ] {
        assert_eq!(
            titles(&done(ctx, None, query(&asked)).await),
            found,
            "{asked}"
        );
    }
    let unknown = json!({"fields": [{"field": "nope", "op": "eq", "value": 3}]});
    assert_eq!(refused(ctx, None, query(&unknown)).await, "invalid");
}

fn stamp(at: chrono::DateTime<chrono::Utc>) -> String {
    at.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

#[corlith_db::test]
async fn dates_are_kept_while_the_package_may_set_them(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let soon = chrono::Utc::now() + chrono::TimeDelta::seconds(3);
    let make = |title: &str| {
        json!({"do": "save", "item": {"subtype": "story", "title": title,
            "created": "2020-02-03T04:05:06Z", "publish_at": stamp(soon)}})
    };
    let mut made = Vec::new();
    for title in ["Kept", "Edited"] {
        let item = done(ctx, None, make(title)).await;
        assert_eq!(item["status"], false);
        assert!(
            item["created_at"]
                .as_str()
                .is_some_and(|at| at.starts_with("2020-02-03T04:05:06")),
            "{item}"
        );
        made.push(Uuid::parse_str(item["id"].as_str().expect("an id")).expect("a uuid"));
    }
    // Somebody changed the second since: what they wrote is not published by it.
    let raw = ctx.entities.get_raw(made[1]).await.expect("there");
    ctx.entities
        .update(raw.id, raw.revision_id, raw.data(), RevisionMeta::default())
        .await
        .expect("changes");
    assert_eq!(dates::run_due(ctx).await.expect("runs"), 0);
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
    assert_eq!(dates::run_due(ctx).await.expect("runs"), 1);
    assert!(ctx.entities.get_raw(made[0]).await.expect("there").status);
    assert!(!ctx.entities.get_raw(made[1]).await.expect("there").status);

    // In a person's name it takes their right to schedule.
    let editor = person(ctx, "eddie", &EDITOR).await;
    let later = stamp(chrono::Utc::now() + chrono::TimeDelta::days(1));
    for date in ["publish_at", "unpublish_at"] {
        let call = save(None, json!({ "title": "Mine", date: later }));
        assert_eq!(refused(ctx, Some(&editor), call).await, "capability_denied");
    }
    let past = json!({"do": "save", "item": {"id": made[1], "publish_at": "2020-01-01T00:00:00Z"}});
    assert_eq!(refused(ctx, None, past).await, "invalid");
}

#[corlith_db::test]
async fn translations_are_drafts_and_a_published_one_is_not_replaced_by_one(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let mut settings = LanguageSettings::default();
    settings.languages.push(Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("languages");
    let item = story(ctx, "Hello", true, None).await;
    let into = |language: &str, title: &str, publish: bool| {
        json!({"do": "translate", "id": item,
            "translation": {"language": language, "title": title, "publish": publish}})
    };
    for language in ["en", "xx", "not a language"] {
        assert_eq!(
            refused(ctx, None, into(language, "x", false)).await,
            "invalid"
        );
    }
    let draft = done(ctx, None, into("fr", "Bonjour", false)).await;
    assert_eq!(
        (&draft["status"], &draft["language"]),
        (&json!(false), &json!("fr"))
    );
    done(ctx, None, into("fr", "Bonjour !", true)).await;
    assert_eq!(
        refused(ctx, None, into("fr", "Salut", false)).await,
        "conflict"
    );
    // A translation is not published by way of the item's own save.
    let direct = json!({"do": "save", "item": {"id": draft["id"], "status": true}});
    assert_eq!(refused(ctx, None, direct).await, "invalid");
    // A person may translate only what they may change.
    let reader = person(ctx, "rita", &["admin.access", "content.view_published"]).await;
    let mut call = into("fr", "Pirate", true);
    call["translation"]["as_visitor"] = json!(true);
    assert_eq!(refused(ctx, Some(&reader), call).await, "capability_denied");
}

// -- preview links --------------------------------------------------------------------------

struct Linked {
    app: App,
    clock: Arc<ManualClock>,
    item: Uuid,
}

async fn linked(db: Db) -> Linked {
    // The interface itself holds the end to 90 days from the real time.
    let clock = ManualClock::new(chrono::Utc::now());
    let shared = Arc::clone(&clock);
    let app = app_with(db, move |builder| builder.clock(shared)).await;
    site(app.context()).await;
    let item = story(app.context(), "Never published", false, None).await;
    Linked { app, clock, item }
}

async fn link(at: &Linked, item: Uuid, days: i64) -> (String, String, String) {
    let until = stamp(at.clock.now() + chrono::TimeDelta::days(days));
    let call = json!({"do": "preview", "id": item, "until": until});
    let made = done(at.app.context(), None, call).await;
    let address = made["address"].as_str().expect("an address").to_owned();
    let rest = address.strip_prefix("/shared-preview/").expect("the page");
    let (id, query) = rest.split_once('?').expect("signed");
    assert_eq!(made["id"], id);
    (id.to_owned(), query.to_owned(), address)
}

async fn opens(at: &Linked, id: &str, query: &str) -> bool {
    match preview::open(at.app.context(), id, query).await {
        Ok(_) => true,
        Err(corlith_core::Error::NotFound(_)) => false,
        Err(error) => panic!("{error}"),
    }
}

#[corlith_db::test]
async fn a_preview_link_shows_the_latest_version_until_it_ends(db: Db) {
    let at = linked(db).await;
    let ctx = at.app.context();
    let (id, query, _) = link(&at, at.item, 2).await;
    let shown = preview::open(ctx, &id, &query).await.expect("opens");
    assert_eq!(shown.presented.entity.title, "Never published");
    done(
        ctx,
        None,
        json!({"do": "save", "item": {"id": at.item, "title": "Edited"}}),
    )
    .await;
    let shown = preview::open(ctx, &id, &query).await.expect("opens");
    assert_eq!(shown.presented.entity.title, "Edited");
    // Expired.
    at.clock
        .advance(std::time::Duration::from_secs(2 * 24 * 3600 + 1));
    assert!(!opens(&at, &id, &query).await);
}

#[corlith_db::test]
async fn attack_a_preview_link_is_neither_forged_moved_nor_used_after_its_end(db: Db) {
    let at = linked(db).await;
    let ctx = at.app.context();
    hire(ctx, "rival").await;
    let other = story(ctx, "Another", false, None).await;
    let (first, first_query, _) = link(&at, at.item, 2).await;
    let (second, second_query, _) = link(&at, other, 30).await;
    // Ends with the first: only the signature tells them apart.
    let (_, same_end, _) = link(&at, other, 2).await;
    assert_ne!(same_end, first_query);
    // Another link's signature, a longer end, a changed signature, none at all.
    let ends = |query: &str| {
        let part = query.split('&').find(|part| part.starts_with("expires="));
        part.expect("an end").to_owned()
    };
    for forged in [
        same_end,
        second_query.clone(),
        first_query.replace(&ends(&first_query), &ends(&second_query)),
        first_query.replace("sig=", "sig=A"),
        ends(&first_query),
        String::new(),
    ] {
        assert!(!opens(&at, &first, &forged).await, "{forged}");
    }
    assert!(!opens(&at, &Uuid::now_v7().to_string(), &first_query).await);
    assert!(opens(&at, &first, &first_query).await);

    // Another package can neither withdraw it nor learn that it is there.
    let withdraw = |id: &str| json!({"do": "withdraw", "id": id});
    assert_eq!(
        tell(ctx, "rival", None, withdraw(&first)).await["ok"],
        false
    );
    assert!(opens(&at, &first, &first_query).await);
    assert_eq!(done(ctx, None, withdraw(&first)).await, true);
    assert_eq!(done(ctx, None, withdraw(&first)).await, false);
    assert!(
        !opens(&at, &first, &first_query).await,
        "replayed after it was withdrawn"
    );

    // Longer than allowed, or over already.
    for days in [91, -1] {
        let until = stamp(at.clock.now() + chrono::TimeDelta::days(days));
        let call = json!({"do": "preview", "id": at.item, "until": until});
        assert!(tell(ctx, "scribe", None, call).await["error"].is_string());
    }
    // A package that is switched off shows nothing any more.
    let operator = Actor::testing_operator();
    disable(ctx, &operator, None, &id("scribe"), None)
        .await
        .expect("disables");
    assert!(!opens(&at, &second, &second_query).await);
}

/// Every text of a field is written, not the first alone; a field for one takes one.
#[corlith_db::test]
async fn a_field_keeps_all_the_texts_it_is_given(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let mut parts = FieldDefinition::new(id("parts"), "Parts", id("formatted_text"));
    parts.cardinality = corlith_entity::Cardinality::Unlimited;
    let long = Subtype::new(id("content"), id("long"), "Long")
        .with_field(parts)
        .with_field(FieldDefinition::new(
            id("body"),
            "Body",
            id("formatted_text"),
        ));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), long)
        .await
        .expect("subtype");
    let texts = |words: &[&str]| -> Vec<Value> {
        words.iter().map(|word| json!({ "text": word })).collect()
    };
    let save = |field: &str, words: &[&str]| {
        json!({ "do": "save", "item": { "subtype": "long", "title": "Long",
            "text_lists": { field: texts(words) } } })
    };
    let made = done(
        ctx,
        None,
        save("parts", &["<p>One</p>", "<p>Two</p>", "<script>x</script>"]),
    )
    .await;
    let kept = made["fields"]["parts"].as_array().expect("a list");
    assert_eq!(kept.len(), 3, "{made}");
    assert_eq!(kept[1]["value"], "<p>Two</p>");
    // In the package's format, as one text is.
    assert!(kept.iter().all(|text| text["format"] == kept[0]["format"]));
    let fewer = json!({ "do": "save", "item": { "id": made["id"],
        "text_lists": { "parts": texts(&["<p>Only</p>"]) } } });
    let now = done(ctx, None, fewer).await;
    assert_eq!(now["fields"]["parts"].as_array().map(Vec::len), Some(1));
    for (field, words) in [("body", &["a", "b"][..]), ("body", &[]), ("title", &["a"])] {
        let code = refused(ctx, None, save(field, words)).await;
        assert_eq!(code, "invalid", "{field} {words:?}");
    }
    assert_eq!(
        done(ctx, None, save("body", &["a"])).await["fields"]["body"]["value"],
        "a"
    );
}
