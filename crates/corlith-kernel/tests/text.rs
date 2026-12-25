//! Text formats end to end at the kernel level, on every backend: the built-in formats as
//! configuration, compiled at start (an invalid one stops it), their permissions and grants,
//! the checks on every save (create, update, revert, writes without an author, values a
//! hook handler altered), rendering through the cache and `restore`, format changes through
//! the authority gate (widening needs full authority, audited) and configuration import.

use std::collections::BTreeSet;
use std::rc::Rc;

use std::collections::BTreeMap;

use corlith_auth::{NewRole, NewUser, Principal, User};
use corlith_core::{Error, HookBus, Identifier, handler_fn};
use corlith_db::Db;
use corlith_entity::{
    Cardinality, EntityData, FieldDefinition, FormattedText, NewEntity, RevisionMeta, Subtype,
};
use corlith_kernel::config_transfer::Documents;
use corlith_kernel::governance::{self, Actor, AuditQuery, audit_log};
use corlith_kernel::text::{self, FORMAT_UPDATE, TEXT_ADMINISTER, loosen_by_admins};
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use corlith_text::TextFormat;
use html5ever::tendril::TendrilSink;
use html5ever::{LocalName, QualName, ns};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

const PASSWORD: &str = "correct horse battery staple";

/// Markup that would run script if any of it survived, in every format's syntax.
const HOSTILE: &str = "Intro **md**\n\n<script>window.pwned=1</script><img src=x onerror=\"window.pwned=1\">\
     <a href=\"javascript:window.pwned=1\">link</a><p onclick=\"x()\">kept <strong>bold</strong></p>\
     <svg onload=\"window.pwned=1\"></svg>[md](javascript:alert(1))";

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

async fn app(db: Db) -> App {
    AppBuilder::testing(db).build().await.expect("builds")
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

async fn principal(ctx: &AppContext, user: &User) -> Principal {
    ctx.access
        .principal_for(Some(user.id))
        .await
        .expect("principal")
}

/// A `note` subtype with a single `body` and a multi-valued `extra` formatted-text field.
async fn notes(ctx: &AppContext) {
    let subtype = Subtype::new(name("content"), name("note"), "Note")
        .with_field(FieldDefinition::new(
            name("body"),
            "Body",
            name("formatted_text"),
        ))
        .with_field(
            FieldDefinition::new(name("extra"), "Extra", name("formatted_text"))
                .cardinality(Cardinality::Unlimited),
        );
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("subtype");
}

const NOTE_PERMISSIONS: [&str; 2] = ["content.note.create", "content.note.edit_any"];

fn text_value(format: &str, value: &str) -> Value {
    json!({ "value": value, "format": format })
}

fn edit(fields: Value) -> EntityEdit {
    EntityEdit {
        title: "Note".to_owned(),
        published: true,
        fields: match fields {
            Value::Object(map) => map,
            _ => Map::new(),
        },
    }
}

fn field_errors(error: &Error, key: &str) -> Vec<String> {
    match error {
        Error::Validation(errors) => errors.get(key).iter().map(ToString::to_string).collect(),
        other => panic!("expected a validation error, got {other:?}"),
    }
}

/// Everything in `html` (parsed as a browser parses a `div`'s content) that could run
/// script: script-capable elements, event handlers and script URLs.
fn script_in(html: &str) -> Vec<String> {
    let dom = html5ever::parse_fragment(
        RcDom::default(),
        Default::default(),
        QualName::new(None, ns!(html), LocalName::from("div")),
        Vec::new(),
        true,
    )
    .one(html);
    let mut found = Vec::new();
    let mut stack: Vec<Handle> = vec![Rc::clone(&dom.document)];
    while let Some(node) = stack.pop() {
        if let NodeData::Element { name, attrs, .. } = &node.data {
            let local = &*name.local;
            if name.ns != ns!(html)
                || matches!(
                    local,
                    "script" | "style" | "iframe" | "object" | "embed" | "svg"
                )
            {
                found.push(format!("element {local}"));
            }
            for attr in attrs.borrow().iter() {
                let value = attr.value.to_ascii_lowercase();
                if attr.name.local.starts_with("on")
                    || value.trim_start().starts_with("javascript:")
                    || value.trim_start().starts_with("data:")
                {
                    found.push(format!("attribute {}={}", attr.name.local, attr.value));
                }
            }
        }
        stack.extend(node.children.borrow().iter().cloned());
    }
    found
}

#[corlith_db::test]
async fn built_in_formats_are_installed_with_their_permissions_and_grants(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let names: Vec<String> = ctx
        .text
        .formats()
        .await
        .expect("formats")
        .iter()
        .map(|format| format.format().name.to_string())
        .collect();
    assert_eq!(names, ["basic", "markdown", "plain", "rich"]);
    for (format, restricted) in [
        ("plain", false),
        ("basic", false),
        ("rich", true),
        ("markdown", true),
    ] {
        let permission = ctx
            .permissions
            .get(&format!("text.format.{format}.use"))
            .expect("declared");
        assert_eq!(permission.restricted, restricted, "{format}");
        assert!(
            ctx.config
                .get(&format!("text.format.{format}"))
                .await
                .expect("reads")
                .is_some()
        );
    }
    assert!(
        ctx.permissions
            .get(TEXT_ADMINISTER)
            .expect("declared")
            .restricted
    );
    // Everyone who writes may use plain and basic; nobody holds the rest by default.
    let granted: BTreeSet<String> = ctx
        .roles
        .permissions_of("authenticated")
        .await
        .expect("grants")
        .into_iter()
        .collect();
    assert!(granted.contains("text.format.plain.use"));
    assert!(granted.contains("text.format.basic.use"));
    assert!(!granted.contains("text.format.rich.use"));
    let anonymous = ctx.roles.permissions_of("anonymous").await.expect("grants");
    assert!(anonymous.iter().all(|p| !p.starts_with("text.")));
    let installed = audit_log(
        ctx,
        &AuditQuery {
            action: Some(text::FORMAT_INSTALL.name().to_owned()),
            limit: 10,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log");
    assert_eq!(installed.entries.len(), 4);
}

#[corlith_db::test]
async fn a_stored_format_that_does_not_compile_stops_the_start(db: Db) {
    let first = app(db.clone()).await;
    // Stored behind the gate's back (a direct database edit): a policy allowing `script`.
    let mut evil = serde_json::to_value(TextFormat::basic().expect("built in")).expect("json");
    evil["name"] = json!("evil");
    evil["policy"]["elements"]["script"] = json!([]);
    first
        .context()
        .config
        .set("text.format.evil", &evil)
        .await
        .expect("stored");
    drop(first);
    let error = AppBuilder::testing(db.clone())
        .build()
        .await
        .expect_err("refuses to start");
    let message = error.to_string();
    assert!(message.contains("text.format.evil"), "{message}");
    assert!(message.contains("script"), "{message}");

    // A format whose images come from a host the site does not allow stops it too.
    let ctx_db = db.clone();
    let mut hosted = serde_json::to_value(TextFormat::rich().expect("built in")).expect("json");
    hosted["policy"]["images"] = json!({ "hosts": ["img.example.org"], "max_dimension": 2000 });
    let store = corlith_entity::ConfigStore::new(ctx_db.clone());
    store.delete("text.format.evil").await.expect("deleted");
    store
        .set("text.format.rich", &hosted)
        .await
        .expect("stored");
    let refused = AppBuilder::testing(ctx_db.clone())
        .build()
        .await
        .expect_err("refuses to start");
    assert!(
        refused.to_string().contains("text.image_hosts"),
        "{refused}"
    );
    // Listed in `[text]`: it starts.
    AppBuilder::testing(ctx_db)
        .settings(|settings| settings.text.image_hosts = vec!["img.example.org".into()])
        .build()
        .await
        .expect("starts with the host allowed");
}

#[corlith_db::test]
async fn saving_needs_the_formats_permission_on_create_update_and_revert(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    notes(ctx).await;
    role(ctx, "writer", &NOTE_PERMISSIONS).await;
    let mut rich_role = NOTE_PERMISSIONS.to_vec();
    rich_role.push("text.format.rich.use");
    role(ctx, "senior", &rich_role).await;
    let writer = principal(ctx, &user(ctx, "wendy", &["writer"]).await).await;
    let senior = principal(ctx, &user(ctx, "sam", &["senior"]).await).await;

    // Basic: every signed-in author.
    let note = ctx
        .entity_access
        .create(
            &writer,
            name("content"),
            name("note"),
            edit(json!({ "body": text_value("basic", "<p>Hello <strong>there</strong></p>") })),
        )
        .await
        .expect("basic is allowed");

    // Rich: refused without its permission, on create and on update.
    let refused = ctx
        .entity_access
        .create(
            &writer,
            name("content"),
            name("note"),
            edit(json!({ "body": text_value("rich", "<p>x</p>") })),
        )
        .await
        .expect_err("rich needs its permission");
    let messages = field_errors(&refused, "fields.body");
    assert!(
        messages
            .iter()
            .any(|m| m.contains("may not use") && m.contains("Rich HTML")),
        "{messages:?}"
    );
    let refused = ctx
        .entity_access
        .update(
            &writer,
            note.id,
            note.revision_id,
            edit(json!({ "body": text_value("rich", "<p>x</p>") })),
        )
        .await
        .expect_err("rich needs its permission on update too");
    assert!(!field_errors(&refused, "fields.body").is_empty());
    // Multi-valued: the item is named.
    let refused = ctx
        .entity_access
        .create(
            &writer,
            name("content"),
            name("note"),
            edit(json!({ "extra": [text_value("basic", "a"), text_value("markdown", "b")] })),
        )
        .await
        .expect_err("markdown needs its permission");
    assert!(
        field_errors(&refused, "fields.extra")
            .iter()
            .any(|m| m.starts_with("item 2:")),
        "{refused:?}"
    );
    // An unknown format, and a malformed value.
    let unknown = ctx
        .entity_access
        .create(
            &senior,
            name("content"),
            name("note"),
            edit(json!({ "body": text_value("fancy", "x") })),
        )
        .await
        .expect_err("unknown format");
    assert!(
        field_errors(&unknown, "fields.body")
            .iter()
            .any(|m| m.contains("does not exist"))
    );
    let malformed = ctx
        .entity_access
        .create(
            &senior,
            name("content"),
            name("note"),
            edit(json!({ "body": "<script>x</script>" })),
        )
        .await
        .expect_err("a bare string is not formatted text");
    assert!(!field_errors(&malformed, "fields.body").is_empty());

    // A senior author writes rich text; the writer may still edit the note's title and keep
    // that value unchanged, but not change it, and not restore it once replaced.
    let note = ctx
        .entity_access
        .update(
            &senior,
            note.id,
            note.revision_id,
            edit(json!({ "body": text_value("rich", "<h2>Rich</h2><p>text</p>") })),
        )
        .await
        .expect("senior may use rich");
    let rich_revision = note.revision_id;
    let mut kept = edit(json!({ "body": text_value("rich", "<h2>Rich</h2><p>text</p>") }));
    kept.title = "Renamed".into();
    let note = ctx
        .entity_access
        .update(&writer, note.id, note.revision_id, kept)
        .await
        .expect("an unchanged value is kept without the permission");
    assert_eq!(note.title, "Renamed");
    let changed = ctx
        .entity_access
        .update(
            &writer,
            note.id,
            note.revision_id,
            edit(json!({ "body": text_value("rich", "<h2>Rich</h2><p>changed</p>") })),
        )
        .await
        .expect_err("changing rich text needs the permission");
    assert!(!field_errors(&changed, "fields.body").is_empty());
    let note = ctx
        .entity_access
        .update(
            &writer,
            note.id,
            note.revision_id,
            edit(json!({ "body": text_value("basic", "<p>plain again</p>") })),
        )
        .await
        .expect("back to basic");
    let reverted = ctx
        .entity_access
        .revert(&writer, note.id, rich_revision)
        .await
        .expect_err("restoring rich text needs the permission");
    assert!(!field_errors(&reverted, "fields.body").is_empty());
    ctx.entity_access
        .revert(&senior, note.id, rich_revision)
        .await
        .expect("the senior author may restore it");
}

#[corlith_db::test]
async fn limits_are_the_authors_errors_and_never_quote_the_text(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    notes(ctx).await;
    role(ctx, "writer", &NOTE_PERMISSIONS).await;
    let writer = principal(ctx, &user(ctx, "wendy", &["writer"]).await).await;
    let mut basic = TextFormat::basic().expect("built in");
    basic.limits.max_input_bytes = 64;
    text::save_format(ctx, &Actor::testing_operator(), basic)
        .await
        .expect("narrowing");
    let secret = "SECRET-MARKER ".repeat(10);
    let error = ctx
        .entity_access
        .create(
            &writer,
            name("content"),
            name("note"),
            edit(json!({ "body": text_value("basic", &secret) })),
        )
        .await
        .expect_err("over the limit");
    let messages = field_errors(&error, "fields.body");
    assert!(
        messages.iter().any(|m| m.contains("at most 64")),
        "{messages:?}"
    );
    assert!(!error.to_string().contains("SECRET-MARKER"), "{error}");
    let deep = "<em>".repeat(60);
    let error = ctx
        .entity_access
        .create(
            &writer,
            name("content"),
            name("note"),
            edit(json!({ "body": text_value("plain", &deep) })),
        )
        .await;
    // Plain text escapes everything: nesting cannot exceed anything, it is text.
    assert!(error.is_ok(), "{error:?}");
}

#[corlith_db::test]
async fn writes_without_an_author_keep_but_never_write_formatted_text(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    notes(ctx).await;
    let data = |value: Value| {
        NewEntity::new(
            name("content"),
            name("note"),
            EntityData::new("Direct").field("body", value),
        )
    };
    // The unchecked service with no author: refused (a plugin's writes take this path).
    let refused = ctx
        .entities
        .create(
            data(text_value("basic", "<p>x</p>")),
            RevisionMeta::default(),
        )
        .await
        .expect_err("no author");
    assert!(
        field_errors(&refused, "fields.body")
            .iter()
            .any(|m| m.contains("signed-in author or the site"))
    );
    // Compiled-in code writing as the site: any format.
    let entity = text::as_site(ctx.entities.create(
        data(text_value("rich", "<p>by the site</p>")),
        RevisionMeta::default(),
    ))
    .await
    .expect("the site may write");
    // Without an author, the stored value may be kept (other fields change).
    ctx.entities
        .edit(
            entity.id,
            entity.revision_id,
            RevisionMeta::default(),
            |data| {
                data.title = "Kept".into();
                Ok(())
            },
        )
        .await
        .expect("kept unchanged");

    // A save a hook handler makes inside an author's save is not the author's.
    role(ctx, "writer", &NOTE_PERMISSIONS).await;
    let writer = principal(ctx, &user(ctx, "wendy", &["writer"]).await).await;
    let entities = ctx.entities.clone();
    let nested = std::sync::Arc::new(tokio::sync::Mutex::new(None));
    let seen = std::sync::Arc::clone(&nested);
    ctx.hooks.register(
        "entity.content.note.before_save",
        "nesting",
        HookBus::DEFAULT_PRIORITY,
        handler_fn(move |payload: Value| {
            let entities = entities.clone();
            let seen = std::sync::Arc::clone(&seen);
            async move {
                if payload["title"] == json!("Outer") {
                    let result = entities
                        .create(
                            NewEntity::new(
                                name("content"),
                                name("note"),
                                EntityData::new("Inner").field(
                                    "body",
                                    json!({ "value": "<p>inner</p>", "format": "basic" }),
                                ),
                            ),
                            RevisionMeta::default(),
                        )
                        .await;
                    *seen.lock().await = Some(result.is_ok());
                }
                Ok(payload)
            }
        }),
    );
    let mut outer = edit(json!({ "body": text_value("basic", "<p>outer</p>") }));
    outer.title = "Outer".into();
    ctx.entity_access
        .create(&writer, name("content"), name("note"), outer)
        .await
        .expect("the author's own save");
    assert_eq!(
        *nested.lock().await,
        Some(false),
        "the nested save had no author"
    );
}

#[corlith_db::test]
async fn values_a_hook_handler_alters_are_source_text_checked_and_sanitised(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    notes(ctx).await;
    role(ctx, "writer", &NOTE_PERMISSIONS).await;
    let writer = principal(ctx, &user(ctx, "wendy", &["writer"]).await).await;
    // Stands in for a plugin's `before_save` reply (the same bus, the same JSON; no example
    // plugin subscribes to `before_save`): it rewrites the body.
    ctx.hooks.register(
        "entity.content.note.before_save",
        "alterer",
        HookBus::DEFAULT_PRIORITY,
        handler_fn(|mut payload: Value| async move {
            let title = payload["title"].as_str().unwrap_or("basic").to_owned();
            // `keep:<format>`: the handler sends back what the writer submitted.
            if !title.starts_with("keep:") {
                payload["fields"]["body"] = json!({ "value": HOSTILE, "format": title });
            }
            Ok(payload)
        }),
    );
    let save = |format: &str| {
        let mut values = edit(json!({ "body": text_value("plain", "harmless") }));
        values.title = format.to_owned();
        values
    };
    // Altered to text the writer did not submit, in any format (even one the author may
    // use): refused, the handler's value is not the author's (eleventh review B1).
    for format in ["rich", "basic", "plain"] {
        let refused = ctx
            .entity_access
            .create(&writer, name("content"), name("note"), save(format))
            .await
            .expect_err("a handler's text is not the writer's");
        assert!(
            !field_errors(&refused, "fields.body").is_empty(),
            "{format}"
        );
    }
    // What the author submitted, passed through by a handler: stored as source, rendered
    // through the sanitiser.
    for format in ["basic", "plain"] {
        let mut values = edit(json!({ "body": text_value(format, HOSTILE) }));
        values.title = format!("keep:{format}");
        let saved = ctx
            .entity_access
            .create(&writer, name("content"), name("note"), values)
            .await
            .expect("saved");
        let stored = FormattedText::from_value(&saved.fields["body"]).expect("formatted");
        assert_eq!(stored.value, HOSTILE);
        let html = ctx.text.render(&stored).await;
        assert!(
            script_in(html.as_str()).is_empty(),
            "{format}: {}",
            html.as_str()
        );
    }
}

#[corlith_db::test]
async fn every_format_renders_hostile_input_harmless_and_keeps_allowed_markup(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    for (format, kept) in [
        ("plain", "&lt;p"),
        ("basic", "<strong>bold</strong>"),
        ("rich", "<strong>bold</strong>"),
        ("markdown", "<strong>md</strong>"),
    ] {
        let html = ctx
            .text
            .render(&FormattedText {
                value: HOSTILE.to_owned(),
                format: name(format),
            })
            .await;
        assert!(
            script_in(html.as_str()).is_empty(),
            "{format}: {}",
            html.as_str()
        );
        assert!(html.as_str().contains(kept), "{format}: {}", html.as_str());
    }
}

#[corlith_db::test]
async fn rendered_text_is_cached_by_cache_key_and_read_back_only_through_restore(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let text = FormattedText {
        value: "<p>cached <strong>text</strong></p>".into(),
        format: name("basic"),
    };
    let format = ctx.text.format("basic").await.expect("format");
    let key = format!(
        "{}:{}",
        format.cache_key(),
        hex::encode(Sha256::digest(text.value.as_bytes()))
    );
    let bin = ctx.cache.bin(name("text"));
    // A poisoned entry under the very key (as if the cache's storage were tampered with):
    // what is read back is sanitised again, so nothing in it runs.
    bin.get_or_compute(&key, || async {
        Ok(corlith_cache::Computed::value(
            b"<p>poisoned</p><script>window.pwned=1</script><img src=x onerror=alert(1)>".to_vec(),
            Vec::new(),
        ))
    })
    .await
    .expect("stored");
    let html = ctx.text.render(&text).await;
    assert!(html.as_str().contains("poisoned"), "{}", html.as_str());
    assert!(script_in(html.as_str()).is_empty(), "{}", html.as_str());

    // A fresh text is rendered once and then served from the entry its key names.
    let fresh = FormattedText {
        value: "<p>fresh <strong>text</strong></p>".into(),
        format: name("basic"),
    };
    let first = ctx.text.render(&fresh).await;
    let fresh_key = format!(
        "{}:{}",
        format.cache_key(),
        hex::encode(Sha256::digest(fresh.value.as_bytes()))
    );
    assert!(bin.get(&fresh_key).await.expect("reads").is_some());
    assert_eq!(ctx.text.render(&fresh).await, first);

    // Changing the format changes its key and drops what was rendered from it.
    let mut narrower = TextFormat::basic().expect("built in");
    narrower.policy.elements.remove("strong");
    text::save_format(ctx, &Actor::testing_operator(), narrower)
        .await
        .expect("saved");
    assert!(bin.get(&fresh_key).await.expect("reads").is_none());
    let changed = ctx.text.format("basic").await.expect("format");
    assert_ne!(changed.cache_key(), format.cache_key());
    let after = ctx.text.render(&fresh).await;
    assert!(!after.as_str().contains("<strong>"), "{}", after.as_str());
    assert!(after.as_str().contains("fresh text"), "{}", after.as_str());
}

/// Only links that leave the site are kept from search engines, and what a visitor wrote says so
/// whatever the format does. No text rendered for one is served for another.
#[corlith_db::test]
async fn links_to_the_site_itself_may_be_followed(db: Db) {
    let app = AppBuilder::testing(db)
        .settings(|settings| settings.app.base_url = "https://site.example".into())
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    let text = FormattedText {
        value: "<p><a href=\"/a\">a</a> <a href=\"HTTPS://Site.Example:443/b\">b</a> \
                <a href=\"https://other.example/\">c</a></p>"
            .into(),
        format: name("basic"),
    };
    let rels = |html: &str| -> Vec<String> {
        let parts = html.split("rel=\"noopener noreferrer").skip(1);
        let ends = parts.filter_map(|part| part.split('"').next());
        ends.map(|end| end.trim().to_owned()).collect()
    };
    let strict = ctx.text.render(&text).await;
    assert_eq!(rels(strict.as_str()), ["", "", "nofollow"]);
    let visitors = ctx.text.render_of_visitor(&text).await;
    assert_eq!(rels(visitors.as_str()), ["", "", "nofollow ugc"]);
    // Again, from where rendered text is kept.
    assert_eq!(ctx.text.render(&text).await, strict);
    assert_eq!(ctx.text.render_of_visitor(&text).await, visitors);
    let teaser = ctx.text.summary(&text, 3).await;
    assert_eq!(rels(teaser.as_str()), ["", ""]);

    // In a package's page: its own text, and what is said in a thread.
    let said = json!({ "type": "rich_text", "text": text.value });
    let entry = json!({ "name": "Ada", "children": [{ "type": "section", "title": "S", "children": [said] }] });
    let document: corlith_plugin::ui::UiDocument = serde_json::from_value(json!({
        "version": 1, "title": "T",
        "body": [said, { "type": "thread", "label": "Comments",
                         "entries": [{ "name": "Bo", "children": [said], "answers": [entry] }] }],
    }))
    .expect("a document");
    let shown = corlith_kernel::plugin_public::documents::prepare(
        ctx,
        &name("shop"),
        None,
        &document,
        corlith_kernel::plugin_public::documents::Shown::ToVisitors,
    )
    .await
    .expect("drawn");
    let html = |at: &str| {
        let at = shown
            .pointer(at)
            .and_then(|node| node.pointer("/html/safe_html"));
        rels(at.and_then(Value::as_str).expect("rendered"))
    };
    assert_eq!(html("/body/0"), ["", "", "nofollow"]);
    for at in ["/children/0", "/answers/0/children/0/children/0"] {
        let at = format!("/body/1/entries/0{at}");
        assert_eq!(html(&at), ["", "", "nofollow ugc"], "{at}");
    }

    let mut lax = TextFormat::basic().expect("built in");
    lax.policy.links.nofollow = false;
    text::save_format(ctx, &Actor::testing_operator(), lax)
        .await
        .expect("saved");
    assert_eq!(rels(ctx.text.render(&text).await.as_str()), ["", "", ""]);
    let visitors = ctx.text.render_of_visitor(&text).await;
    assert_eq!(rels(visitors.as_str()), ["", "", "nofollow ugc"]);
}

#[corlith_db::test]
async fn format_changes_go_through_the_gate_and_widening_needs_full_authority(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "typesetter", &["admin.access", TEXT_ADMINISTER]).await;
    let typesetter = user(ctx, "tess", &["typesetter"]).await;
    role(ctx, "nobody", &["admin.access"]).await;
    let nobody = user(ctx, "nora", &["nobody"]).await;
    let basic = TextFormat::basic().expect("built in");

    // Without `text.administer`: refused.
    let mut relabelled = basic.clone();
    relabelled.label = "Simple".into();
    assert!(matches!(
        text::save_format(ctx, &Actor::unattended(nobody.id), relabelled.clone()).await,
        Err(Error::AccessDenied(_))
    ));
    // A narrowing or relabelling: the limited administrator may.
    let saved = text::save_format(ctx, &Actor::unattended(typesetter.id), relabelled)
        .await
        .expect("relabelled");
    assert_eq!(saved.format.version, 2);
    assert!(saved.widening.is_empty());

    // Widening (images in basic): administrators only.
    let mut wider = saved.format.clone();
    wider.policy.elements.insert(
        "img".into(),
        ["src".to_owned(), "alt".to_owned()].into_iter().collect(),
    );
    let refused = text::save_format(ctx, &Actor::unattended(typesetter.id), wider.clone())
        .await
        .expect_err("widening");
    assert!(
        matches!(&refused, Error::AccessDenied(message) if *message == loosen_by_admins()),
        "{refused:?}"
    );
    assert_eq!(
        ctx.text
            .format("basic")
            .await
            .expect("format")
            .format()
            .version,
        2
    );
    let widened = text::save_format(ctx, &Actor::testing_operator(), wider)
        .await
        .expect("an operator may");
    assert!(widened.widening.iter().any(|w| w.contains("`img`")));
    // It now keeps more than basic HTML: its permission is restricted.
    assert!(
        ctx.permissions
            .get("text.format.basic.use")
            .expect("declared")
            .restricted
    );
    // Script cannot be allowed by anyone.
    let mut script = widened.format.clone();
    script
        .policy
        .elements
        .insert("script".into(), BTreeSet::new());
    assert!(matches!(
        text::save_format(ctx, &Actor::testing_operator(), script).await,
        Err(Error::Validation(_))
    ));
    // Every change is audited with what it widened.
    let entries = audit_log(
        ctx,
        &AuditQuery {
            action: Some(FORMAT_UPDATE.name().to_owned()),
            limit: 10,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries;
    assert_eq!(entries.len(), 2);
    assert!(
        entries
            .iter()
            .any(|entry| entry.summary["widening"].to_string().contains("img"))
    );
    assert!(
        entries
            .iter()
            .all(|entry| entry.target == "text.format.basic")
    );
}

fn documents(entries: &[(&str, Value)]) -> Documents {
    let dir = tempfile::tempdir().expect("dir");
    for (name, value) in entries {
        std::fs::write(
            dir.path().join(format!("{name}.yml")),
            serde_yaml_ng::to_string(value).expect("yaml"),
        )
        .expect("written");
    }
    Documents::from_dir(dir.path()).expect("documents")
}

#[corlith_db::test]
async fn configuration_import_of_formats_is_checked_and_widening_needs_full_authority(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "typesetter", &["admin.access", TEXT_ADMINISTER]).await;
    let typesetter = Actor::unattended(user(ctx, "tess", &["typesetter"]).await.id);
    let stored = ctx.config.list("text.format.").await.expect("stored");
    // The export holds the formats (for whoever administers them).
    let exported = corlith_kernel::config_transfer::export_documents(ctx, &typesetter)
        .await
        .expect("export");
    assert_eq!(
        exported.keys().cloned().collect::<Vec<_>>(),
        stored.keys().cloned().collect::<Vec<_>>()
    );
    let with = |name: &str, value: Value| -> Vec<(&str, Value)> {
        let mut all: Vec<(&str, Value)> = stored
            .iter()
            .filter(|(stored, _)| stored.as_str() != name)
            .map(|(name, value)| (name.as_str(), value.clone()))
            .collect();
        all.push((
            stored
                .keys()
                .find(|stored| stored.as_str() == name)
                .map(String::as_str)
                .unwrap_or("text.format.new"),
            value,
        ));
        all
    };

    // A stored-XSS attempt through an import: a format allowing script or event handlers.
    for (element, attributes) in [("script", json!([])), ("p", json!(["onclick"]))] {
        let mut evil = stored["text.format.basic"].clone();
        evil["policy"]["elements"][element] = attributes;
        let error = governance::import_config(
            ctx,
            &Actor::testing_operator(),
            documents(&with("text.format.basic", evil)),
            false,
        )
        .await
        .expect_err("refused");
        assert!(error.to_string().contains("text.format.basic"), "{error}");
    }

    // Widening through an import: the limited administrator is refused, an operator not.
    let mut wider = stored["text.format.basic"].clone();
    wider["policy"]["url_schemes"] = json!(["http", "https", "mailto", "tel"]);
    let refused = governance::import_config(
        ctx,
        &typesetter,
        documents(&with("text.format.basic", wider.clone())),
        false,
    )
    .await
    .expect_err("widening");
    assert!(matches!(refused, Error::AccessDenied(_)), "{refused:?}");
    let summary = governance::import_config(
        ctx,
        &Actor::testing_operator(),
        documents(&with("text.format.basic", wider)),
        false,
    )
    .await
    .expect("imported");
    assert_eq!(summary.updated, ["text.format.basic"]);
    let basic = ctx.text.format("basic").await.expect("format");
    assert!(basic.format().policy.url_schemes.contains("tel"));
    // A narrowing import by the limited administrator is fine.
    let mut narrower = ctx
        .config
        .get("text.format.basic")
        .await
        .expect("reads")
        .expect("stored");
    narrower["policy"]["url_schemes"] = json!(["https"]);
    governance::import_config(
        ctx,
        &typesetter,
        documents(&with("text.format.basic", narrower)),
        false,
    )
    .await
    .expect("narrowing");
    assert_eq!(
        ctx.text
            .format("basic")
            .await
            .expect("format")
            .format()
            .policy
            .url_schemes
            .len(),
        1
    );
}

/// An import that deletes a format content is written in says so, at its dry run and after.
#[corlith_db::test]
async fn an_import_that_deletes_a_format_in_use_warns(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    notes(ctx).await;
    let mut kept = ctx
        .text
        .format("basic")
        .await
        .expect("basic")
        .format()
        .clone();
    kept.name = name("mine");
    kept.label = "Mine".to_owned();
    let operator = Actor::testing_operator();
    let export = async || {
        corlith_kernel::config_transfer::export_documents(ctx, &operator)
            .await
            .expect("export")
    };
    let import = async |all: BTreeMap<String, Value>, dry_run| {
        let all: Vec<(&str, Value)> = all
            .iter()
            .map(|(name, value)| (name.as_str(), value.clone()))
            .collect();
        governance::import_config(ctx, &operator, documents(&all), dry_run)
            .await
            .expect("import")
    };
    let mut all = export().await;
    all.insert(
        "text.format.mine".to_owned(),
        serde_json::to_value(&kept).expect("json"),
    );
    import(all, false).await;
    role(
        ctx,
        "writer",
        &[
            NOTE_PERMISSIONS[0],
            NOTE_PERMISSIONS[1],
            "text.format.mine.use",
        ],
    )
    .await;
    let writer = user(ctx, "wim", &["writer"]).await;
    let writer = principal(ctx, &writer).await;
    let without = async |dry_run| {
        let mut all = export().await;
        all.remove("text.format.mine");
        import(all, dry_run).await
    };
    assert!(
        without(true).await.warnings.is_empty(),
        "nothing uses it yet"
    );
    for text in ["one", "two"] {
        ctx.entity_access
            .create(
                &writer,
                name("content"),
                name("note"),
                edit(json!({ "body": text_value("mine", text) })),
            )
            .await
            .expect("note");
    }
    for dry_run in [true, false] {
        let summary = without(dry_run).await;
        assert_eq!(summary.deleted, ["text.format.mine"]);
        assert!(
            summary.warnings.iter().any(|warning| {
                warning.contains("mine") && warning.contains('2') && warning.contains("plain text")
            }),
            "{:?}",
            summary.warnings
        );
    }
}

#[corlith_db::test]
async fn another_instance_sees_a_format_change(db: Db) {
    let one = app(db.clone()).await;
    let two = app(db).await;
    let mut narrower = TextFormat::basic().expect("built in");
    narrower.label = "Basic (narrow)".into();
    text::save_format(one.context(), &Actor::testing_operator(), narrower)
        .await
        .expect("saved");
    let seen = two.context().text.format("basic").await.expect("format");
    assert_eq!(seen.format().label, "Basic (narrow)");
    assert_eq!(seen.format().version, 2);
}
