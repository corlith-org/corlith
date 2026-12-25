//! `content:visible` through a real guest, `examples/plugins/scribe`: a package that holds it reads
//! published content and terms as whoever asks may see them, and learns of nothing else, neither
//! from an answer nor from a count, a cursor, an order or an error.

use std::collections::BTreeSet;

use corlith_auth::{NewRole, NewUser, User};
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_entity::{EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::AppContext;
use corlith_kernel::governance::Actor;
use corlith_kernel::language::{self, Direction, Language, LanguageSettings};
use corlith_kernel::plugin_admin;
use corlith_kernel::plugin_public::pieces;
use corlith_plugin::{PluginPrincipal, PluginRequest};
use corlith_theme::PageKind;
use corlith_theme::placements::PageContext;
use serde_json::{Value, json};
use uuid::Uuid;

mod common_clerk;
use common_clerk::{app, id, install_and_enable, package_of};

/// The scribe with `content:visible` in place of `reads`, and `extra` at the end of its manifest.
fn scribe(name: &str, reads: &str, extra: &str) -> Vec<u8> {
    package_of("scribe", name, "1.0.0", |manifest| {
        // The parts of the administration need the right to read everything.
        let mut parts = manifest.split("\n[[");
        let mut kept = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            if !part.starts_with("panels") && !part.starts_with("list_") {
                kept.push_str("\n[[");
                kept.push_str(part);
            }
        }
        kept.replace("\"entity:read:content\"", reads) + extra
    })
}

async fn call(ctx: &AppContext, who: Option<&User>, call: &Value) -> Value {
    call_as(ctx, "scribe", who, "POST", call).await
}

async fn call_as(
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

fn query(asked: &Value) -> Value {
    json!({ "do": "query", "query": asked })
}

fn get(item: Uuid) -> Value {
    json!({ "do": "get", "id": item, "options": {} })
}

fn titles(answer: &Value) -> Vec<&str> {
    let items = answer["ok"]["items"].as_array();
    let items = items.unwrap_or_else(|| panic!("no page: {answer}"));
    items
        .iter()
        .filter_map(|item| item["title"].as_str())
        .collect()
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
    let mail = format!("{name}@example.com");
    let new = NewUser::new(name, mail, "correct horse battery staple");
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

async fn site(ctx: &AppContext) {
    let story = Subtype::new(id("content"), id("story"), "Story")
        .with_field(FieldDefinition::new(id("summary"), "Summary", id("text")))
        .with_field(FieldDefinition::new(id("weight"), "Weight", id("integer")));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), story)
        .await
        .expect("subtype");
    install_and_enable(ctx, "scribe", &scribe("scribe", "\"content:visible\"", "")).await;
}

async fn story(ctx: &AppContext, title: &str, published: bool) -> Uuid {
    let mut data = EntityData::new(title).published(published);
    data.fields
        .insert("summary".into(), json!(format!("About {title}")));
    let new = NewEntity::new(id("content"), id("story"), data);
    let made = ctx.entities.create(new, RevisionMeta::default()).await;
    made.expect("made").id
}

/// Refuse a view of every item whose title starts with `Secret`, as a module's access hook does.
/// Nothing narrows the query itself.
fn keep_secrets(ctx: &AppContext) {
    let hook = handler_fn(|payload: Value| async move {
        let title = payload["entity"]["title"].as_str().unwrap_or_default();
        Ok(json!({ "allowed": !title.starts_with("Secret") }))
    });
    ctx.hooks
        .register("entity.content.access", "keeper", 0, hook);
}

#[corlith_db::test]
async fn attack_drafts_are_there_for_nobody(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let editor = person(ctx, "eddie", &EDITOR).await;
    let shown = story(ctx, "Shown", true).await;
    let draft = story(ctx, "Draft", false).await;
    // One that will be published, and one taken back.
    install_and_enable(
        ctx,
        "writer",
        &scribe("writer", "\"entity:read:content\"", ""),
    )
    .await;
    let soon = json!({ "do": "save", "item": { "subtype": "story", "title": "Tomorrow",
        "publish_at": (chrono::Utc::now() + chrono::TimeDelta::days(1))
            .format("%Y-%m-%dT%H:%M:%SZ").to_string() } });
    let soon = call_as(ctx, "writer", None, "POST", &soon).await;
    let soon = Uuid::parse_str(soon["ok"]["id"].as_str().expect("made")).expect("a uuid");
    let back = story(ctx, "Withdrawn", true).await;
    let raw = ctx.entities.get_raw(back).await.expect("there");
    let data = raw.data().published(false);
    ctx.entities
        .update(back, raw.revision_id, data, RevisionMeta::default())
        .await
        .expect("taken back");

    // An editor sees no more through the package than a visitor, however it asks.
    for who in [None, Some(&editor)] {
        for options in [json!({}), json!({ "as_visitor": true })] {
            for hidden in [draft, soon, back, Uuid::now_v7()] {
                let asked = json!({ "do": "get", "id": hidden, "options": options });
                assert_eq!(call(ctx, who, &asked).await, json!({ "ok": null }));
            }
            let mut asked = get(shown);
            asked["options"] = options.clone();
            assert_eq!(call(ctx, who, &asked).await["ok"]["title"], "Shown");
        }
        for (asked, found) in [
            (json!({}), vec!["Shown"]),
            (json!({ "as_visitor": true }), vec!["Shown"]),
            (json!({ "status": true }), vec!["Shown"]),
            (json!({ "status": false }), vec![]),
            (json!({ "title_contains": "Draft" }), vec![]),
            (
                json!({ "changed": { "from": "2001-01-01T00:00:00Z" } }),
                vec!["Shown"],
            ),
            (
                json!({ "fields": [{ "field": "summary", "op": "eq", "value": "About Draft" }] }),
                vec![],
            ),
            (
                json!({ "order": { "by": "title" }, "limit": 1 }),
                vec!["Shown"],
            ),
        ] {
            let answer = call(ctx, who, &query(&asked)).await;
            assert_eq!(titles(&answer), found, "{asked}");
            assert_eq!(answer["ok"]["next"], Value::Null, "{asked}");
        }
    }
    // It writes nothing and reads no other type.
    let other = json!({ "do": "get", "type": "media", "id": shown, "options": {} });
    assert_eq!(
        call(ctx, Some(&editor), &other).await["error"],
        "capability_denied"
    );
    let other = json!({ "do": "query", "type": "user", "query": {} });
    assert_eq!(
        call(ctx, Some(&editor), &other).await["error"],
        "capability_denied"
    );
}

/// A version waiting for review is not in the item, nor told of, even to who may see it.
#[corlith_db::test]
async fn attack_a_waiting_version_is_not_told_of(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let editor = person(ctx, "eddie", &EDITOR).await;
    let item = story(ctx, "Live", true).await;
    let raw = ctx.entities.get_raw(item).await.expect("there");
    let mut waiting = raw.data();
    waiting.title = "Waiting".into();
    ctx.entities
        .save_pending(
            item,
            raw.revision_id,
            waiting,
            "draft".into(),
            RevisionMeta::default(),
        )
        .await
        .expect("waits");
    let raw = ctx.entities.get_raw(item).await.expect("there");
    assert!(raw.pending.is_some());
    let one = call(ctx, Some(&editor), &get(item)).await;
    let list = call(ctx, Some(&editor), &query(&json!({}))).await;
    for shown in [&one["ok"], &list["ok"]["items"][0]] {
        assert_eq!(
            (&shown["title"], shown.get("pending")),
            (&json!("Live"), None)
        );
    }
    let staged = call(ctx, Some(&editor), &query(&json!({ "stage": "draft" }))).await;
    assert!(titles(&staged).is_empty(), "{staged}");
}

#[corlith_db::test]
async fn attack_no_language_shows_what_another_hides(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let editor = person(ctx, "eddie", &EDITOR).await;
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
    install_and_enable(
        ctx,
        "writer",
        &scribe("writer", "\"entity:read:content\"", ""),
    )
    .await;
    let shown = story(ctx, "Hello", true).await;
    let draft = story(ctx, "Draft", false).await;
    let mut versions = Vec::new();
    for (item, title, publish) in [(shown, "Bonjour", false), (draft, "Brouillon", true)] {
        let asked = json!({ "do": "translate", "id": item,
            "translation": { "language": "fr", "title": title, "publish": publish } });
        let made = call_as(ctx, "writer", None, "POST", &asked).await;
        let made = made["ok"]["id"]
            .as_str()
            .unwrap_or_else(|| panic!("{made}"));
        versions.push(Uuid::parse_str(made).expect("a uuid"));
    }
    // An unpublished version of a published item, and a published one of an unpublished item.
    for who in [None, Some(&editor)] {
        for version in &versions {
            assert_eq!(call(ctx, who, &get(*version)).await, json!({ "ok": null }));
        }
        let french = call(ctx, who, &query(&json!({ "language": "fr" }))).await;
        assert!(titles(&french).is_empty(), "{french}");
    }
}

/// An item only an access hook hides leaves no gap: no short page, no place in the cursor, no
/// `next` that leads nowhere.
#[corlith_db::test]
async fn attack_pages_and_cursors_count_nothing_hidden(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let editor = person(ctx, "eddie", &EDITOR).await;
    // In the order of their titles or weights: hidden ones before, between and after.
    for title in ["Ada", "Secret 1", "Secret 2", "Tom", "Secret 3", "Zoe"] {
        story(ctx, title, true).await;
    }
    keep_secrets(ctx);
    let hidden = call(ctx, None, &query(&json!({ "title_contains": "Secret" }))).await;
    assert_eq!(hidden, json!({ "ok": { "items": [], "next": null } }));
    for order in [
        json!({ "by": "title" }),
        json!({ "by": "created" }),
        json!({ "by": "position", "list": "x" }),
    ] {
        for (limit, pages) in [(1, 3), (2, 2), (3, 1)] {
            let mut asked = json!({ "order": order, "limit": limit });
            let mut seen = Vec::new();
            for page in 1..=pages {
                let answer = call(ctx, None, &query(&asked)).await;
                let found = titles(&answer);
                seen.extend(found.iter().map(|title| (*title).to_owned()));
                assert_eq!(
                    found.len(),
                    if page < pages {
                        limit
                    } else {
                        3 - limit * (pages - 1)
                    }
                );
                assert_eq!(
                    answer["ok"]["next"].is_string(),
                    page < pages,
                    "{asked}: {answer}"
                );
                asked["cursor"] = answer["ok"]["next"].clone();
            }
            assert_eq!(seen, ["Ada", "Tom", "Zoe"], "{order} {limit}");
        }
    }
    // A place of one's own choice, or one from another query or person, would count them.
    let by_title = json!({ "order": { "by": "title" }, "limit": 1 });
    let first = call(ctx, None, &query(&by_title)).await;
    let cursor = first["ok"]["next"].as_str().expect("more").to_owned();
    let with = |cursor: &str, change: Value| {
        let mut asked = by_title.clone();
        asked["cursor"] = json!(cursor);
        for (key, value) in change.as_object().expect("an object") {
            asked[key] = value.clone();
        }
        query(&asked)
    };
    for (what, who, asked) in [
        ("a number", None, with("2", json!({}))),
        (
            "a changed one",
            None,
            with(&format!("00{}", &cursor[2..]), json!({})),
        ),
        (
            "another query's",
            None,
            with(&cursor, json!({ "title_contains": "o" })),
        ),
        (
            "another order's",
            None,
            with(&cursor, json!({ "descending": true })),
        ),
        ("another person's", Some(&editor), with(&cursor, json!({}))),
    ] {
        if what == "a changed one" && cursor.starts_with("00") {
            continue;
        }
        assert_eq!(call(ctx, who, &asked).await["error"], "invalid", "{what}");
    }
    let next = call(ctx, None, &with(&cursor, json!({ "limit": 5 }))).await;
    assert_eq!(titles(&next), ["Tom", "Zoe"]);
}

/// While something hides fields, no filter and no order by a field: which items match, and where
/// they stand, would tell the value.
#[corlith_db::test]
async fn attack_hidden_fields_are_neither_shown_nor_asked_about(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let item = story(ctx, "Shown", true).await;
    let hide = handler_fn(|_: Value| async move { Ok(json!({ "hidden": ["summary"] })) });
    ctx.hooks
        .register("entity.content.view_fields", "keeper", 0, hide);
    let shown = call(ctx, None, &get(item)).await;
    assert_eq!(shown["ok"]["fields"].get("summary"), None, "{shown}");
    for asked in [
        json!({ "fields": [{ "field": "summary", "op": "eq", "value": "About Shown" }] }),
        json!({ "order": { "by": "field", "field": "summary" } }),
    ] {
        let answer = call(ctx, None, &query(&asked)).await;
        assert_eq!(answer["error"], "capability_denied", "{asked}");
    }
    let author = json!({ "author": Uuid::now_v7() });
    assert_eq!(
        call(ctx, None, &query(&author)).await["error"],
        "capability_denied"
    );
}

/// A job, a hook and a piece have no visitor: what they read is what anyone may see. A hook that
/// decides who sees what does not ask at all.
#[corlith_db::test]
async fn nobody_in_particular_sees_what_anyone_may(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let members = handler_fn(|payload: Value| async move {
        let members = payload["entity"]["title"].as_str() == Some("Members");
        let signed_in = payload["principal_class"].as_str() == Some("authenticated");
        Ok(json!({ "allowed": !members || signed_in }))
    });
    ctx.hooks
        .register("entity.content.access", "club", 0, members);
    story(ctx, "Members", true).await;
    story(ctx, "Shown", true).await;
    let member = person(ctx, "mia", &["content.view_published"]).await;
    let all = query(&json!({ "order": { "by": "title" } }));
    let seen = call(ctx, Some(&member), &all).await;
    assert_eq!(titles(&seen), ["Members", "Shown"]);
    assert_eq!(titles(&call(ctx, None, &all).await), ["Shown"]);

    // The member queues the job: it is still nobody's.
    call(ctx, Some(&member), &json!({ "do": "keep", "call": all })).await;
    call(ctx, Some(&member), &json!({ "do": "later" })).await;
    let runner = InlineRunner::new(ctx.jobs.jobs().clone());
    runner.run_queue("packages").await.expect("runs");
    let kept = call(ctx, None, &json!({ "do": "kept" })).await;
    assert_eq!(titles(&kept["ok"]), ["Shown"]);
}

#[corlith_db::test]
async fn attack_a_hook_on_entities_does_not_ask_what_it_decides(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let hooked = "\n[[hooks]]\nname = \"entity.content.saved\"\n";
    let reads = "\"entity:read:content\", \"content:visible\"";
    install_and_enable(ctx, "watcher", &scribe("watcher", reads, hooked)).await;
    let asked = query(&json!({ "as_visitor": true }));
    let keep = json!({ "do": "keep", "call": asked });
    call_as(ctx, "watcher", None, "POST", &keep).await;
    story(ctx, "Shown", true).await;
    for _ in 0..200 {
        let kept = call_as(ctx, "watcher", None, "POST", &json!({ "do": "kept" })).await;
        if kept["ok"].is_object() {
            assert_eq!(kept["ok"]["error"], "capability_denied", "{kept}");
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the hook was not called");
}

/// Review 51, BB7. An access hook that asks another package for the item it decides about would be
/// asked again for that, without an end. Here the hook is the host's, and asks as the broker does
/// for a package's.
#[corlith_db::test]
async fn attack_a_hook_on_entities_does_not_wait_for_itself_through_a_package(db: Db) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let item = story(ctx, "Shown", true).await;
    call(ctx, None, &json!({ "do": "keep", "call": get(item) })).await;
    let times = Arc::new(AtomicUsize::new(0));
    let (told, _keep) = tokio::sync::watch::channel(Value::Null);
    let answers = told.subscribe();
    let (asking, counted) = (ctx.clone(), Arc::clone(&times));
    let hook = handler_fn(move |_: Value| {
        counted.fetch_add(1, Ordering::SeqCst);
        let (ctx, told) = (asking.clone(), told.clone());
        async move {
            let nested = corlith_plugin::NestedCall {
                callee: id("scribe"),
                name: "do".into(),
                call: corlith_plugin::packages::ActionCall {
                    from: corlith_plugin::packages::CallFrom::Package { id: "club".into() },
                    payload: json!({}),
                },
                chain: vec![id("club")],
                scope: None,
                entity_hook: true,
                class: None,
                deadline: Instant::now() + Duration::from_secs(5),
            };
            let answer = ctx.plugins.manager().run_action(nested).await;
            told.send_replace(answer.unwrap_or_else(|error| json!(error.to_string())));
            Ok(json!({ "allowed": true }))
        }
    });
    ctx.hooks.register("entity.content.access", "club", 0, hook);
    let nobody = ctx.access.principal_for(None).await.expect("anonymous");
    let seen = ctx.entity_access.viewable(&nobody, item).await;
    seen.expect("the hook allows it");
    assert_eq!(
        answers.borrow()["error"],
        "capability_denied",
        "{:?}",
        answers.borrow()
    );
    assert_eq!(times.load(Ordering::SeqCst), 1, "asked once");
}

/// A piece kept for every visitor holds what anyone may see, and forgets what is taken back.
#[corlith_db::test]
async fn attack_a_kept_piece_does_not_outlive_what_it_shows(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let piece = "\n[[hooks]]\nname = \"scribe.piece\"\n\n[[pieces]]\nname = \"titles\"\n\
        title = \"Titles\"\ndescription = \"What there is to read.\"\ncache = \"page\"\n";
    let story_type = Subtype::new(id("content"), id("story"), "Story")
        .with_field(FieldDefinition::new(id("summary"), "Summary", id("text")));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), story_type)
        .await
        .expect("subtype");
    let reads = "\"content:visible\", \"page:pieces\"";
    install_and_enable(ctx, "scribe", &scribe("scribe", reads, piece)).await;
    story(ctx, "Draft", false).await;
    let item = story(ctx, "Shown", true).await;
    let editor = person(ctx, "eddie", &EDITOR).await;
    let draw = async |who: Option<Uuid>| {
        let principal = ctx.access.principal_for(who).await.expect("principal");
        let page = PageContext {
            kind: PageKind::Home,
            path: "/",
            language: "en",
            subtype: None,
            shows: None,
        };
        let placed = serde_json::from_value(json!({ "plugin": "scribe", "name": "titles" }));
        let shown = pieces::draw(ctx, &principal, &page, &placed.expect("placed")).await;
        Value::Object(shown.expect("drawn")).to_string()
    };
    for who in [None, Some(editor.id)] {
        let shown = draw(who).await;
        assert!(
            shown.contains("Shown") && !shown.contains("Draft"),
            "{shown}"
        );
    }
    let raw = ctx.entities.get_raw(item).await.expect("there");
    let data = raw.data().published(false);
    ctx.entities
        .update(item, raw.revision_id, data, RevisionMeta::default())
        .await
        .expect("taken back");
    assert!(!draw(None).await.contains("Shown"), "still shown");
}

/// Neither does a card of the dashboard, which is kept for its minutes otherwise.
#[corlith_db::test]
async fn attack_a_kept_card_does_not_outlive_what_it_shows(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let admin = person(ctx, "root", &["admin.access", "plugin.scribe.call"]).await;
    let principal = ctx.access.principal_for(Some(admin.id)).await;
    let principal = principal.expect("principal");
    let draw = async || {
        let card = plugin_admin::draw_card(ctx, &principal, &id("scribe"), "scores", "en").await;
        card.expect("drawn").title
    };
    // What setting the site up left to do may still run, and forgets the first drawing.
    let mut kept = draw().await;
    for _ in 0..10 {
        let next = draw().await;
        if next == kept {
            break;
        }
        kept = next;
    }
    assert_eq!(draw().await, kept, "it is kept");
    story(ctx, "Shown", true).await;
    assert_ne!(draw().await, kept);
    // While an access hook decides, which may go by what no write tells of, none is kept.
    let open = handler_fn(|_: Value| async { Ok(json!({ "allowed": true })) });
    ctx.hooks.register("entity.content.access", "club", 0, open);
    let drawn = [draw().await, draw().await, draw().await];
    assert!(drawn[0] != drawn[1] && drawn[1] != drawn[2], "{drawn:?}");
}

/// Every kind of write that can close content has a kept piece drawn anew.
#[corlith_db::test]
async fn attack_no_write_leaves_a_kept_piece_as_it_was(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let piece = "\n[[hooks]]\nname = \"scribe.piece\"\n\n[[pieces]]\nname = \"titles\"\n\
        title = \"Titles\"\ndescription = \"What there is to read.\"\ncache = \"page\"\n";
    let story_type = Subtype::new(id("content"), id("story"), "Story")
        .with_field(FieldDefinition::new(id("summary"), "Summary", id("text")));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), story_type.clone())
        .await
        .expect("subtype");
    let reads = "\"content:visible\", \"page:pieces\", \"kv\"";
    let package = scribe("scribe", reads, piece);
    install_and_enable(ctx, "scribe", &package).await;
    let item = story(ctx, "Shown", true).await;
    story(ctx, "Other", true).await;
    let member = person(ctx, "mia", &["content.view_published"]).await;
    let draw = async |who: Option<Uuid>| {
        let principal = ctx.access.principal_for(who).await.expect("principal");
        let page = PageContext {
            kind: PageKind::Home,
            path: "/",
            language: "en",
            subtype: None,
            shows: None,
        };
        let placed = serde_json::from_value(json!({ "plugin": "scribe", "name": "titles" }));
        let shown = pieces::draw(ctx, &principal, &page, &placed.expect("placed")).await;
        shown.map(|shown| Value::Object(shown).to_string())
    };
    let space = corlith_kernel::host::kv_namespace(&id("scribe")).expect("a name");
    let space = ctx.kv.namespace(space);
    let mark = async |text: &str| space.set("mark", &json!(text)).await.expect("stored");
    // Never the same twice: what is seen is then one drawing and no other.
    let mut marks = (0..).map(|n: u32| format!("mark {n}."));
    let mut next = move || marks.next().expect("another");
    let writes = ["item", "content type", "site", "package", "role"];
    for what in writes {
        // Until one is kept: what the last write left to do may still run.
        let mut now = String::new();
        let mut kept = false;
        for _ in 0..20 {
            draw(None).await;
            now = next();
            mark(&now).await;
            kept = draw(None).await.is_some_and(|shown| !shown.contains(&now));
            if kept {
                break;
            }
        }
        assert!(kept, "{what}: nothing is kept, so this shows nothing");
        match what {
            "item" => {
                let raw = ctx.entities.get_raw(item).await.expect("there");
                let data = raw.data().published(false);
                let done =
                    ctx.entities
                        .update(item, raw.revision_id, data, RevisionMeta::default());
                done.await.expect("taken back");
            }
            "content type" => {
                let mut changed = story_type.clone();
                changed.label = "Tale".into();
                ctx.entity_access
                    .update_subtype(&Actor::testing_operator(), changed)
                    .await
                    .expect("changed");
            }
            "site" => {
                let mut site = ctx.site().await.expect("the site");
                site.visitor_account_links = false;
                ctx.save_site(site).await.expect("saved");
            }
            "package" => {
                common_clerk::remove(ctx, "scribe").await;
                assert_eq!(draw(None).await, None, "a package that is gone");
                install_and_enable(ctx, "scribe", &package).await;
                mark(&now).await;
            }
            _ => {
                let lost = ["content.view_published".to_owned()];
                let operator = Actor::testing_operator();
                for role in ["anonymous", "authenticated"] {
                    corlith_kernel::governance::change_grants(
                        ctx,
                        &operator,
                        role,
                        &[],
                        &lost,
                        true,
                    )
                    .await
                    .expect("withdrawn");
                }
            }
        }
        let shown = draw(None).await.expect("drawn");
        assert!(shown.contains(&now), "{what}: still as it was: {shown}");
        assert!(!shown.contains("Shown"), "{what}: {shown}");
        assert_eq!(shown.contains("Other"), what != "role", "{what}: {shown}");
    }
    // A piece of this kind asks as nobody in particular, so a role of one's own opens nothing in it
    // that could stay when the role is taken away.
    let shown = draw(Some(member.id)).await.expect("drawn");
    assert!(!shown.contains("Other"), "{shown}");
}

#[corlith_db::test]
async fn terms_are_read_as_content_is(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let topics = Subtype::new(id("term"), id("topics"), "Topics");
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), topics)
        .await
        .expect("a set");
    let mut made = Vec::new();
    for (title, published) in [("Open", true), ("Closed", false)] {
        let data = EntityData::new(title).published(published);
        let new = NewEntity::new(id("term"), id("topics"), data);
        let term = ctx.entities.create(new, RevisionMeta::default()).await;
        made.push(term.expect("made").id);
    }
    let ask = |mut asked: Value| {
        asked["type"] = json!("term");
        asked
    };
    let list = call(ctx, None, &ask(query(&json!({})))).await;
    assert_eq!(titles(&list), ["Open"]);
    assert_eq!(
        call(ctx, None, &ask(get(made[0]))).await["ok"]["title"],
        "Open"
    );
    assert_eq!(
        call(ctx, None, &ask(get(made[1]))).await,
        json!({ "ok": null })
    );
}

/// Review 51, BB1. An access hook may decide by what no write of content tells of (another
/// package's records, the clock). The page cache is off while there is one, and no such piece is
/// kept. (The reviewer's test first drew until one was kept, to be sure that it showed something.
/// None is any more, so this one sees instead that the hook is asked at every drawing.)
#[corlith_db::test]
async fn attack_a_kept_piece_does_not_outlive_an_access_hooks_answer(db: Db) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let app = app(db).await;
    let ctx = app.context();
    let piece = "\n[[hooks]]\nname = \"scribe.piece\"\n\n[[pieces]]\nname = \"titles\"\n\
        title = \"Titles\"\ndescription = \"What there is to read.\"\ncache = \"page\"\n";
    let story_type = Subtype::new(id("content"), id("story"), "Story")
        .with_field(FieldDefinition::new(id("summary"), "Summary", id("text")));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), story_type)
        .await
        .expect("subtype");
    let reads = "\"content:visible\", \"page:pieces\"";
    install_and_enable(ctx, "scribe", &scribe("scribe", reads, piece)).await;
    story(ctx, "Shown", true).await;
    let closed = Arc::new(AtomicBool::new(false));
    let state = Arc::clone(&closed);
    let times = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = Arc::clone(&times);
    let hook = handler_fn(move |_: Value| {
        count.fetch_add(1, Ordering::SeqCst);
        let open = !state.load(Ordering::SeqCst);
        async move { Ok(json!({ "allowed": open })) }
    });
    ctx.hooks.register("entity.content.access", "club", 0, hook);
    let nobody = ctx.access.principal_for(None).await.expect("anonymous");
    assert!(
        ctx.pages.bypass_reason(&nobody).is_some(),
        "no page is kept"
    );
    let draw = async || {
        let page = PageContext {
            kind: PageKind::Home,
            path: "/",
            language: "en",
            subtype: None,
            shows: None,
        };
        let placed = serde_json::from_value(json!({ "plugin": "scribe", "name": "titles" }));
        let shown = pieces::draw(ctx, &nobody, &page, &placed.expect("placed")).await;
        Value::Object(shown.expect("drawn")).to_string()
    };
    for _ in 0..3 {
        let before = times.load(Ordering::SeqCst);
        assert!(draw().await.contains("Shown"));
        assert!(times.load(Ordering::SeqCst) > before, "the hook is asked");
    }
    closed.store(true, Ordering::SeqCst);
    let asked = call(ctx, None, &query(&json!({}))).await;
    assert!(
        titles(&asked).is_empty(),
        "closed to a direct question: {asked}"
    );
    assert!(
        !draw().await.contains("Shown"),
        "the kept piece still shows it"
    );
}

/// Review 51, BB5. The site shows no version in a language that is switched off: no address, no
/// search result, not in the item's `languages`.
#[corlith_db::test]
async fn attack_a_language_that_is_off_is_not_read(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let save = async |enabled: bool| {
        let mut settings = LanguageSettings::default();
        settings.languages.push(Language {
            code: "fr".into(),
            name: "Français".into(),
            direction: Direction::Ltr,
            enabled,
            prefix: None,
            domain: None,
        });
        language::save_settings(ctx, &Actor::testing_operator(), settings)
            .await
            .expect("languages");
    };
    save(true).await;
    let reads = "\"entity:read:content\"";
    install_and_enable(ctx, "writer", &scribe("writer", reads, "")).await;
    let item = story(ctx, "Hello", true).await;
    let asked = json!({ "do": "translate", "id": item,
        "translation": { "language": "fr", "title": "Bonjour", "publish": true } });
    let made = call_as(ctx, "writer", None, "POST", &asked).await;
    let made = Uuid::parse_str(made["ok"]["id"].as_str().expect("made")).expect("a uuid");
    assert_eq!(call(ctx, None, &get(made)).await["ok"]["title"], "Bonjour");
    save(false).await;
    let french = call(ctx, None, &query(&json!({ "language": "fr" }))).await;
    assert!(titles(&french).is_empty(), "{french}");
    assert_eq!(call(ctx, None, &get(made)).await, json!({ "ok": null }));
}

/// Review 51: rights that change between two pages of a list. The cursor stays the person's, and
/// the next page is decided anew.
#[corlith_db::test]
async fn rights_lost_between_two_pages_count_at_once(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    for title in ["Ada", "Tom", "Zoe"] {
        story(ctx, title, true).await;
    }
    let by = corlith_auth::testing::authorized();
    let member = person(ctx, "mia", &["content.view_published"]).await;
    let mut asked = json!({ "order": { "by": "title" }, "limit": 1 });
    let first = call(ctx, Some(&member), &query(&asked)).await;
    assert_eq!(titles(&first), ["Ada"]);
    asked["cursor"] = first["ok"]["next"].clone();
    let none: [&str; 0] = [];
    for role in ["mia_role", "authenticated", "anonymous"] {
        ctx.roles
            .set_permissions(&by, role, none)
            .await
            .expect("taken away");
    }
    let next = call(ctx, Some(&member), &query(&asked)).await;
    assert_eq!(next, json!({ "ok": { "items": [], "next": null } }));
    assert_eq!(titles(&call(ctx, None, &query(&json!({}))).await).len(), 0);
}

/// Review 51, BB3. The guide says of `readonly` and `hidden` that what the browser sends is never
/// read. In the administration, leaving the ticket out has it read.
#[corlith_db::test]
async fn attack_a_fixed_value_is_fixed_without_its_ticket_too(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let body = b"price=1&holder=eve%40example.org".to_vec();
    let mut request = PluginRequest {
        method: "POST".into(),
        path: "call".into(),
        headers: vec![(
            "content-type".into(),
            "application/x-www-form-urlencoded".into(),
        )],
        body: body.clone(),
        ..PluginRequest::default()
    };
    // Whatever the body is said to be: a package may read it as a form all the same.
    for kind in ["application/x-www-form-urlencoded", "text/plain", ""] {
        request.headers = vec![("content-type".into(), kind.into())];
        let held = corlith_kernel::plugin_public::hold(ctx, &id("scribe"), &mut request).await;
        assert!(
            held.is_err() || request.body != body,
            "the browser's own values go on to the package, unmarked"
        );
    }
    request.body.clear();
    let held = corlith_kernel::plugin_public::hold(ctx, &id("scribe"), &mut request).await;
    assert_eq!(held.expect("nothing to hold"), None);
}

/// Review 51, BB4. A form sent by `GET` has no ticket, so nothing in it can be fixed.
#[test]
fn a_get_form_promises_no_fixed_value() {
    use corlith_plugin::ui::{Form, FormField, FormMethod, Input, UiDocument, UiNode};
    let value = Input::Email {
        value: "ada@example.org".into(),
    };
    let mut form = Form::new("/plugins/shop/find", "Find")
        .with(FormField::new("holder", "Holder", value).readonly());
    form.method = FormMethod::Get;
    let page = UiDocument::new("T").push(UiNode::Form(form));
    assert!(page.validate("/plugins/shop/").is_err());
}

/// Review 51, second part, BB10. An item that is withdrawn after it was found to be published, and
/// before it is loaded, is not shown. The access hook, asked between the two, withdraws it.
#[corlith_db::test]
async fn attack_an_item_withdrawn_between_two_reads_is_not_shown(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let item = story(ctx, "Shown", true).await;
    assert_eq!(call(ctx, None, &get(item)).await["ok"]["title"], "Shown");
    let inside = ctx.clone();
    let hook = handler_fn(move |_: Value| {
        let ctx = inside.clone();
        async move {
            let raw = ctx.entities.get_raw(item).await?;
            if raw.status {
                let mut data = raw.data().published(false);
                data.title = "Withdrawn".into();
                ctx.entities
                    .update(item, raw.revision_id, data, RevisionMeta::default())
                    .await?;
            }
            Ok(json!({ "allowed": true }))
        }
    });
    ctx.hooks
        .register("entity.content.access", "keeper", 0, hook);
    let shown = call(ctx, None, &get(item)).await;
    let raw = ctx.entities.get_raw(item).await.expect("there");
    assert!(!raw.status, "the hook withdrew it");
    assert_eq!(shown, json!({ "ok": null }));
}

/// Review 51, second part, BB13. The guide and the consent sentence say that a job is told only of
/// items the package may read itself. With `content:visible` a job reads what anyone may see, yet
/// is told that an item closed to anyone is there, and for whom.
#[corlith_db::test]
async fn attack_a_job_is_not_told_of_an_item_its_package_may_not_read(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let member = person(ctx, "mia", &["content.view_published"]).await;
    let item = story(ctx, "Members only", true).await;
    // A hook is told whether somebody is signed in, not who.
    let hook = handler_fn(|payload: Value| async move {
        Ok(json!({ "allowed": payload["principal_class"] == "authenticated" }))
    });
    ctx.hooks
        .register("entity.content.access", "keeper", 0, hook);
    let in_a_job = async |asked: Value| {
        call(ctx, None, &json!({ "do": "keep", "call": asked })).await;
        call(ctx, None, &json!({ "do": "later" })).await;
        let runner = InlineRunner::new(ctx.jobs.jobs().clone());
        runner.run_queue("packages").await.expect("runs");
        call(ctx, None, &json!({ "do": "kept" })).await["ok"].take()
    };
    let hers = call(ctx, Some(&member), &get(item)).await;
    assert_eq!(hers["ok"]["title"], "Members only", "Mia may read it");
    let read = in_a_job(get(item)).await;
    assert_eq!(read, json!({ "ok": null }), "the package may not read it");
    let asked = json!({ "do": "sees", "account": member.id,
        "items": [{ "entity_type": "content", "id": item }] });
    let told = in_a_job(asked).await;
    assert_eq!(told, json!({ "ok": [] }), "and is told of it");
}

/// Review 49, fourth part. Why a card just drawn is now and then drawn once more: a change of a
/// content type forgets what is kept in its transaction and, on a task of its own, a second time
/// after it. When that has ended, what is drawn is kept, always; and the change itself never
/// leaves an old card.
#[corlith_db::test]
async fn a_card_is_drawn_twice_only_while_a_change_settles(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let admin = person(ctx, "root", &["admin.access", "plugin.scribe.call"]).await;
    let principal = ctx.access.principal_for(Some(admin.id)).await;
    let principal = principal.expect("principal");
    let draw = async || {
        let card = plugin_admin::draw_card(ctx, &principal, &id("scribe"), "scores", "en").await;
        card.expect("drawn").title
    };
    let mut before = String::new();
    for n in 0..20 {
        let mut story = Subtype::new(id("content"), id("story"), "Story")
            .with_field(FieldDefinition::new(id("summary"), "Summary", id("text")))
            .with_field(FieldDefinition::new(id("weight"), "Weight", id("integer")));
        story.label = format!("Story {n}");
        ctx.entity_access
            .update_subtype(&Actor::testing_operator(), story)
            .await
            .expect("changed");
        assert_ne!(draw().await, before, "{n}: the old card");
        ctx.pages.settle().await;
        before = draw().await;
        assert_eq!(draw().await, before, "{n}: not kept");
    }
}

/// Drawing a kept piece while what it shows is taken back never leaves the old one behind.
#[corlith_db::test]
async fn attack_a_piece_drawn_during_a_write_is_not_kept(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let piece = "\n[[hooks]]\nname = \"scribe.piece\"\n\n[[pieces]]\nname = \"titles\"\n\
        title = \"Titles\"\ndescription = \"What there is to read.\"\ncache = \"page\"\n";
    let story_type = Subtype::new(id("content"), id("story"), "Story")
        .with_field(FieldDefinition::new(id("summary"), "Summary", id("text")));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), story_type)
        .await
        .expect("subtype");
    let reads = "\"content:visible\", \"page:pieces\"";
    install_and_enable(ctx, "scribe", &scribe("scribe", reads, piece)).await;
    ctx.pages.settle().await;
    let draw = async || {
        let principal = ctx.access.principal_for(None).await.expect("principal");
        let page = PageContext {
            kind: PageKind::Home,
            path: "/",
            language: "en",
            subtype: None,
            shows: None,
        };
        let placed = serde_json::from_value(json!({ "plugin": "scribe", "name": "titles" }));
        let shown = pieces::draw(ctx, &principal, &page, &placed.expect("placed")).await;
        Value::Object(shown.expect("drawn")).to_string()
    };
    for n in 0..20 {
        let title = format!("Shown {n}.");
        let item = story(ctx, &title, true).await;
        let raw = ctx.entities.get_raw(item).await.expect("there");
        let data = raw.data().published(false);
        let take_back = ctx
            .entities
            .update(item, raw.revision_id, data, RevisionMeta::default());
        let (_, taken_back) = tokio::join!(draw(), take_back);
        taken_back.expect("taken back");
        assert!(!draw().await.contains(&title), "{title} is still shown");
    }
}

/// An item by its address is what `get` shows, and an address says nothing more.
#[corlith_db::test]
async fn an_address_leads_to_what_may_be_seen_and_tells_of_nothing_else(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let editor = person(ctx, "eddie", &EDITOR).await;
    let reader = scribe("reader", "\"entity:read:content\"", "");
    install_and_enable(ctx, "reader", &reader).await;
    let shown = story(ctx, "Shown", true).await;
    let draft = story(ctx, "Draft", false).await;
    let place = |item: Uuid| format!("/content/{item}");
    let at = |path: &str| json!({ "do": "at", "path": path, "options": {} });
    for who in [None, Some(&editor)] {
        let found = call(ctx, who, &at(&place(shown))).await;
        assert_eq!(found["ok"]["title"], "Shown", "{found}");
        for hidden in [place(draft), place(Uuid::now_v7()), "/nothing".to_owned()] {
            let answer = call(ctx, who, &at(&hidden)).await;
            assert_eq!(answer, json!({ "ok": null }), "{hidden}");
        }
    }
    // With the right to read all of the type, a draft too; of another type nothing.
    let own = call_as(ctx, "reader", None, "POST", &at(&place(draft))).await;
    assert_eq!(own["ok"]["title"], "Draft");
    let mut other = at(&place(shown));
    other["type"] = json!("term");
    let refused = call_as(ctx, "reader", None, "POST", &other).await;
    assert_eq!(refused["error"], "capability_denied");
    assert_eq!(call(ctx, None, &other).await, json!({ "ok": null }));
    let elsewhere = call(ctx, None, &at("https://evil.example/")).await;
    assert_eq!(elsewhere["error"], "invalid");
}

/// The address of a version nobody published leads a visitor's reading nowhere, as the site's page
/// and the web API do: not to the published item it is a version of.
#[corlith_db::test]
async fn attack_the_address_of_a_hidden_version_says_nothing(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let reader = scribe("reader", "\"entity:read:content\"", "");
    install_and_enable(ctx, "reader", &reader).await;
    let editor = person(ctx, "eddie", &EDITOR).await;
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
    let made = |title: &str, language: &str, published| {
        let mut data = EntityData::new(title).published(published);
        data.language = language.to_owned();
        NewEntity::new(id("content"), id("story"), data)
    };
    let meta = RevisionMeta::default;
    // Written in French and published; its version in the site's own language is a draft.
    let french = ctx.entities.create(made("Bonjour", "fr", true), meta());
    let french = french.await.expect("made").id;
    let mut own = made("Secret merger", "en", false);
    own.translation_of = Some(french);
    ctx.entities.create(own, meta()).await.expect("made");
    let mut tx = ctx.db.begin_write().await.expect("begins");
    for (language, path) in [("en", "/secret-merger"), ("und", "/bonjour")] {
        let request = corlith_paths::store::AliasRequest {
            entity_type: "content".into(),
            entity_id: french,
            language: language.to_owned(),
            path: path.into(),
            manual: true,
            sources: Vec::new(),
            leave_redirect: false,
            displace: false,
            keep_redirects: 1,
        };
        corlith_paths::store::assign_alias(&mut tx, &request)
            .await
            .expect("an address");
    }
    tx.commit().await.expect("commits");
    let at = |path: &str| json!({ "do": "at", "path": path, "options": {} });
    let member = person(ctx, "mary", &["content.view_published"]).await;
    for who in [None, Some(&member)] {
        let found = call(ctx, who, &at("/bonjour")).await;
        assert_eq!(found["ok"]["title"], "Bonjour", "{found}");
        let hidden = call(ctx, who, &at("/secret-merger")).await;
        assert_eq!(hidden, json!({ "ok": null }));
    }
    // Who may see the draft is led to the item, as on the site, and told only what is published.
    let led = call(ctx, Some(&editor), &at("/secret-merger")).await;
    assert_eq!(led["ok"]["title"], "Bonjour", "{led}");
    assert!(!led.to_string().contains("Secret merger"), "{led}");
    // A package that may read every item is led there.
    let all = call_as(ctx, "reader", None, "POST", &at("/secret-merger")).await;
    assert_eq!(all["ok"]["title"], "Bonjour", "{all}");
}
