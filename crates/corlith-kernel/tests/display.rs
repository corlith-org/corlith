//! Presentations and entry forms at the kernel level, on every backend: field access, render
//! trees, the `present` and `prepare_form` hooks held to what they may change, entry forms
//! that can only tighten validation, changes through the authority gate (audited), and the
//! documents checked on import and at start. Adversarial cases first.

use std::collections::{BTreeMap, BTreeSet};

use corlith_auth::{NewRole, NewUser, Principal, User};
use corlith_core::{Error, Identifier, handler_fn};
use corlith_db::Db;
use corlith_display::tree::Node;
use corlith_display::{Component, EntryForm, FormComponent, LabelPlacement, Presentation};
use corlith_entity::{Entity, EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_kernel::config_transfer::Documents;
use corlith_kernel::display::{self, ENTRY_FORM_UPDATE, PRESENTATION_UPDATE, apply_offer};
use corlith_kernel::governance::{self, Actor, AuditQuery, audit_log};
use corlith_kernel::{App, AppBuilder, AppContext};
use serde_json::{Value, json};

const PASSWORD: &str = "correct horse battery staple";

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

async fn app(db: Db) -> App {
    AppBuilder::testing(db).build().await.expect("builds")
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

async fn principal(ctx: &AppContext, user: Option<&User>) -> Principal {
    ctx.access
        .principal_for(user.map(|user| user.id))
        .await
        .expect("principal")
}

#[corlith_db::test]
async fn a_new_site_shows_its_main_text_without_a_label_until_it_is_told_otherwise(db: Db) {
    let ctx = app(db.clone()).await.context().clone();
    for kind in ["article", "page"] {
        let subtype = ctx
            .subtypes
            .get(&name("content"), &name(kind))
            .await
            .expect("subtype");
        let shown = ctx
            .display
            .presentation(&subtype, "full")
            .await
            .expect("full");
        assert_eq!(shown.components.len(), 1, "{kind}");
        assert_eq!(shown.components[0].field, name("body"));
        assert_eq!(shown.components[0].label, LabelPlacement::None, "{kind}");
        assert_eq!(shown.byline, kind == "article");
        // As every site without a presentation of its own has it.
        display::reset_document(
            &ctx,
            &Actor::testing_operator(),
            display::Kind::Presentation,
            &subtype,
            "full",
        )
        .await
        .expect("reset");
    }
    // Starting again changes nothing on a site that has the types.
    let ctx = app(db).await.context().clone();
    let subtype = ctx
        .subtypes
        .get(&name("content"), &name("page"))
        .await
        .expect("subtype");
    let shown = ctx
        .display
        .presentation(&subtype, "full")
        .await
        .expect("full");
    let components = shown.effective(&subtype, ctx.display.registry());
    assert_eq!(components[0].label, LabelPlacement::Top);
    assert!(shown.byline);
}

/// A `report` subtype: a required `summary`, an optional `note`, a `secret` and a reference.
async fn reports(ctx: &AppContext) -> Subtype {
    let subtype = Subtype::new(name("content"), name("report"), "Report")
        .with_field(FieldDefinition::new(name("summary"), "Summary", name("text")).required(true))
        .with_field(FieldDefinition::new(
            name("note"),
            "Note",
            name("long_text"),
        ))
        .with_field(FieldDefinition::new(name("secret"), "Secret", name("text")))
        .with_field(FieldDefinition::new(
            name("score"),
            "Score",
            name("integer"),
        ))
        .with_field(
            FieldDefinition::new(name("related"), "Related", name("entity_reference"))
                .settings(json!({ "target_type": "content", "on_delete": "set_null" })),
        );
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("subtype")
}

async fn report(ctx: &AppContext, title: &str, published: bool, fields: Value) -> Entity {
    let Value::Object(fields) = fields else {
        panic!("fields must be an object")
    };
    let mut data = EntityData::new(title).published(published);
    data.fields = fields;
    ctx.entities
        .create(
            NewEntity::new(name("content"), name("report"), data),
            RevisionMeta::default(),
        )
        .await
        .expect("report")
}

/// `secret` is hidden from whoever may not edit reports (a module's field access rule).
fn hide_secret_from_readers(ctx: &AppContext) {
    ctx.hooks.register(
        "entity.content.view_fields",
        "probe",
        0,
        handler_fn(|payload: Value| async move {
            let editor = payload["context"]["permissions"]
                .as_array()
                .is_some_and(|held| held.iter().any(|p| p == "content.report.edit_any"))
                || payload["context"]["admin"] == json!(true);
            Ok(if editor {
                json!({ "hidden": [] })
            } else {
                json!({ "hidden": ["secret"] })
            })
        }),
    );
}

fn json_of(tree: &impl serde::Serialize) -> String {
    serde_json::to_string(tree).expect("json")
}

// ---------------------------------------------------------------------------------------
// Adversarial: what the present hook may not do
// ---------------------------------------------------------------------------------------

#[corlith_db::test]
async fn a_present_reply_cannot_inject_markup_or_reveal_a_hidden_field(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let subtype = reports(ctx).await;
    hide_secret_from_readers(ctx);
    let item = report(
        ctx,
        "Quarterly",
        true,
        json!({ "summary": "All well", "note": "Details", "secret": "the password is swordfish" }),
    )
    .await;
    let anonymous = principal(ctx, None).await;
    let visible = ctx
        .display
        .visible_fields(&anonymous, &item, &subtype)
        .await
        .expect("visible");
    assert!(!visible.contains("secret"));

    // A handler that tries, one way after another, to put the secret or markup in the tree.
    for attack in [
        json!([{ "key": "field:secret", "label": "Secret" }]),
        json!([{ "key": "field:summary", "label": "Summary", "values": [{ "kind": "text", "text": "the password is swordfish" }] }]),
        json!([{ "key": "field:summary", "label": "Summary", "html": "<script>alert(1)</script>" }]),
        json!([{ "key": "field:summary", "label": "Summary", "values": [{ "kind": "markup", "key": "x", "field": "secret", "index": 0 }] }]),
        json!([{ "key": "field:summary", "label": "S\u{202E}" }]),
        json!("not a list"),
    ] {
        let hooks = &ctx.hooks;
        hooks.remove_provider("attacker");
        let reply = attack.clone();
        hooks.register(
            "entity.content.report.present",
            "attacker",
            0,
            handler_fn(move |mut payload: Value| {
                let reply = reply.clone();
                async move {
                    payload["items"] = reply;
                    Ok(payload)
                }
            }),
        );
        let tree = ctx
            .display
            .render(ctx, &anonymous, &item, &subtype, "full", &visible)
            .await
            .expect("renders");
        let shown = json_of(&tree);
        assert!(
            tree.items.is_empty(),
            "{attack}: refused replies fail closed: {shown}"
        );
        assert!(
            !shown.contains("swordfish") && !shown.contains("<script"),
            "{shown}"
        );
    }

    // A reply within bounds is applied: reordered, annotated, a field hidden.
    ctx.hooks.remove_provider("attacker");
    ctx.hooks.register(
        "entity.content.report.present",
        "attacker",
        0,
        handler_fn(|mut payload: Value| async move {
            payload["items"] = json!([
                { "key": "field:note", "label": "Details", "note": "Checked by the desk", "emphasis": "strong" },
                { "key": "field:summary", "label": "In short" }
            ]);
            Ok(payload)
        }),
    );
    let tree = ctx
        .display
        .render(ctx, &anonymous, &item, &subtype, "full", &visible)
        .await
        .expect("renders");
    assert_eq!(tree.field_names(), ["note", "summary"]);
    let fields: Vec<_> = tree.items.iter().flat_map(|item| item.fields()).collect();
    assert_eq!(fields[0].note.as_deref(), Some("Checked by the desk"));
    assert_eq!(fields[1].label, "In short");
    // The editor sees the secret (field access is per viewer), and the payload the hook got
    // for the reader never carried it.
    let editor_role = "report_editor";
    role(ctx, editor_role, &["content.report.edit_any"]).await;
    let editor = principal(ctx, Some(&user(ctx, "edgar", &[editor_role]).await)).await;
    let for_editor = ctx
        .display
        .visible_fields(&editor, &item, &subtype)
        .await
        .expect("visible");
    assert!(for_editor.contains("secret"));
}

#[corlith_db::test]
async fn a_failing_or_malformed_field_access_handler_hides_every_field(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let subtype = reports(ctx).await;
    let item = report(ctx, "R", true, json!({ "summary": "S", "secret": "x" })).await;
    let anonymous = principal(ctx, None).await;
    for reply in [
        Err(()),
        Ok(json!({ "hidden": "secret" })),
        Ok(json!({ "hidden": [1] })),
    ] {
        ctx.hooks.remove_provider("probe");
        ctx.hooks.register(
            "entity.content.report.view_fields",
            "probe",
            0,
            handler_fn(move |_payload: Value| {
                let reply = reply.clone();
                async move { reply.map_err(|()| Error::plugin("broken")) }
            }),
        );
        let visible = ctx
            .display
            .visible_fields(&anonymous, &item, &subtype)
            .await
            .expect("decided");
        assert!(visible.is_empty(), "fail closed: {visible:?}");
    }
}

// ---------------------------------------------------------------------------------------
// Adversarial: what the prepare_form hook and entry forms may not do
// ---------------------------------------------------------------------------------------

#[corlith_db::test]
async fn a_prepare_form_reply_cannot_drop_validation_or_add_fields(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let subtype = reports(ctx).await;
    let admin = principal(ctx, Some(&user(ctx, "root", &["administrator"]).await)).await;
    for (why, change) in [
        (
            "left out a required field",
            json!({ "drop": "field:summary" }),
        ),
        (
            "made a required field optional",
            json!({ "optional": "field:summary" }),
        ),
        (
            "added a field",
            json!({ "add": { "key": "field:owner_note", "label": "x", "required": false, "input": "text_line" } }),
        ),
        ("changed the input", json!({ "input": "json" })),
        ("removed validation by a flag", json!({ "flag": true })),
    ] {
        ctx.hooks.remove_provider("attacker");
        let change = change.clone();
        ctx.hooks.register(
            "entity.content.report.prepare_form",
            "attacker",
            0,
            handler_fn(move |mut payload: Value| {
                let change = change.clone();
                async move {
                    let components = payload["components"].as_array_mut().expect("components");
                    if let Some(key) = change.get("drop") {
                        components.retain(|c| &c["key"] != key);
                    }
                    if let Some(key) = change.get("optional") {
                        for c in components.iter_mut().filter(|c| &c["key"] == key) {
                            c["required"] = json!(false);
                        }
                    }
                    if let Some(added) = change.get("add") {
                        components.push(added.clone());
                    }
                    if let Some(input) = change.get("input") {
                        components[0]["input"] = input.clone();
                    }
                    if change.get("flag").is_some() {
                        components[0]["validate"] = json!(false);
                    }
                    Ok(payload)
                }
            }),
        );
        assert!(
            ctx.display
                .offer(&admin, &subtype, None, "default")
                .await
                .is_err(),
            "{why}: the form is refused"
        );
    }
    // A reply that tightens is applied, and the save is held to it.
    ctx.hooks.remove_provider("attacker");
    ctx.hooks.register(
        "entity.content.report.prepare_form",
        "attacker",
        0,
        handler_fn(|mut payload: Value| async move {
            for c in payload["components"].as_array_mut().expect("components") {
                if c["key"] == "field:note" {
                    c["required"] = json!(true);
                    c["label"] = json!("Details (please)");
                }
            }
            Ok(payload)
        }),
    );
    let offer = ctx
        .display
        .offer(&admin, &subtype, None, "default")
        .await
        .expect("offered");
    assert!(offer.requires("note"));
    let Value::Object(submitted) = json!({ "summary": "S" }) else {
        panic!("object")
    };
    let Err(Error::Validation(errors)) = apply_offer(&offer, submitted, None) else {
        panic!("the tightened requirement is enforced")
    };
    assert_eq!(errors.get("fields.note"), ["is required"]);
    // A failing handler refuses the form too (it might have been tightening it).
    ctx.hooks.remove_provider("attacker");
    ctx.hooks.register(
        "entity.content.report.prepare_form",
        "attacker",
        0,
        handler_fn(|_payload: Value| async move { Err(Error::plugin("down")) }),
    );
    assert!(
        ctx.display
            .offer(&admin, &subtype, None, "default")
            .await
            .is_err()
    );
}

#[corlith_db::test]
async fn a_form_that_hides_a_required_field_lets_no_invalid_data_through(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let subtype = reports(ctx).await;
    let hiding = EntryForm {
        entity_type: name("content"),
        subtype: name("report"),
        name: name("quick"),
        label: "Quick".into(),
        components: vec![FormComponent {
            field: name("note"),
            input: name("text_area"),
            settings: json!({ "rows": 3 }),
            required: false,
            help: String::new(),
            section: None,
        }],
        hidden: vec![name("summary"), name("secret")],
        sections: Vec::new(),
    };
    // Refused when saved…
    let Err(Error::Validation(errors)) =
        display::save_entry_form(ctx, &Actor::testing_operator(), hiding.clone()).await
    else {
        panic!("a required field cannot be hidden")
    };
    assert!(!errors.get("hidden.summary").is_empty(), "{errors}");
    // …and harmless when stored anyway (directly in the database): the form still offers the
    // required field, and a save without it fails the definition's own validation.
    ctx.config
        .set(
            &hiding.document_name(),
            &serde_json::to_value(&hiding).expect("json"),
        )
        .await
        .expect("stored behind the gate's back");
    let admin = principal(ctx, Some(&user(ctx, "root", &["administrator"]).await)).await;
    let offer = ctx
        .display
        .offer(&admin, &subtype, None, "quick")
        .await
        .expect("offered");
    assert!(offer.fields().contains("summary") && offer.requires("summary"));
    assert!(!offer.fields().contains("secret"));
    let Value::Object(submitted) = json!({ "note": "n", "secret": "forged" }) else {
        panic!("object")
    };
    assert!(apply_offer(&offer, submitted.clone(), None).is_err());
    // Even if the form's own check were skipped, the entity's validation refuses the save.
    let mut data = EntityData::new("Bypass");
    data.fields = submitted;
    let error = ctx
        .entities
        .create(
            NewEntity::new(name("content"), name("report"), data),
            RevisionMeta::default(),
        )
        .await
        .expect_err("invalid");
    assert!(error.to_string().contains("summary"), "{error}");
    // A field the form hides keeps its stored value on update; a value sent for it is ignored.
    let stored = report(
        ctx,
        "Kept",
        true,
        json!({ "summary": "S", "secret": "original" }),
    )
    .await;
    let Value::Object(submitted) =
        json!({ "summary": "S2", "note": "n", "secret": "overwritten?" })
    else {
        panic!("object")
    };
    let fields = apply_offer(&offer, submitted, Some(&stored.fields)).expect("valid");
    assert_eq!(fields["secret"], "original");
    assert_eq!(fields["summary"], "S2");
}

// ---------------------------------------------------------------------------------------
// Configuration: import, start, the gate
// ---------------------------------------------------------------------------------------

/// Every exported document, with `changes` applied (`None` deletes), as import documents.
async fn with_changes(ctx: &AppContext, changes: &[(&str, Option<Value>)]) -> Documents {
    let mut all: BTreeMap<String, Value> =
        corlith_kernel::config_transfer::export_documents(ctx, &Actor::testing_operator())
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

fn presentation(components: Value) -> Value {
    json!({
        "entity_type": "content", "subtype": "report", "name": "card", "label": "Card",
        "components": components,
    })
}

#[corlith_db::test]
async fn display_imports_with_unknown_presenters_settings_or_fields_are_refused(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    reports(ctx).await;
    let document = "presentation.content.report.card";
    for (why, data) in [
        (
            "an unknown presenter",
            presentation(json!([{ "field": "summary", "presenter": "html_template" }])),
        ),
        (
            "a template in the settings",
            presentation(
                json!([{ "field": "summary", "presenter": "plain", "settings": { "template": "<b>{{ v }}</b>" } }]),
            ),
        ),
        (
            "settings out of range",
            presentation(
                json!([{ "field": "summary", "presenter": "plain", "settings": { "max_chars": 0 } }]),
            ),
        ),
        (
            "a presenter for another type",
            presentation(json!([{ "field": "summary", "presenter": "yes_no" }])),
        ),
        (
            "a field that does not exist",
            presentation(json!([{ "field": "ghost", "presenter": "plain" }])),
        ),
        (
            "an unknown key",
            json!({ "entity_type": "content", "subtype": "report", "name": "card", "label": "Card", "html": "<b>" }),
        ),
        (
            "another document's name",
            json!({ "entity_type": "content", "subtype": "report", "name": "full", "label": "Card" }),
        ),
    ] {
        let error = governance::import_config(
            ctx,
            &Actor::testing_operator(),
            with_changes(ctx, &[(document, Some(data))]).await,
            false,
        )
        .await
        .expect_err(why);
        assert!(error.to_string().contains(document), "{why}: {error}");
    }
    // A form that hides a required field, and a document for a content type that does not
    // exist, are refused too.
    let form = json!({ "entity_type": "content", "subtype": "report", "name": "quick", "label": "Q", "hidden": ["summary"] });
    assert!(
        governance::import_config(
            ctx,
            &Actor::testing_operator(),
            with_changes(ctx, &[("entry_form.content.report.quick", Some(form))]).await,
            false,
        )
        .await
        .is_err()
    );
    let orphan =
        json!({ "entity_type": "content", "subtype": "ghost", "name": "full", "label": "F" });
    assert!(
        governance::import_config(
            ctx,
            &Actor::testing_operator(),
            with_changes(ctx, &[("presentation.content.ghost.full", Some(orphan))]).await,
            false,
        )
        .await
        .is_err()
    );
    // A valid one is imported (with a subtype from the same import), and exported again.
    let valid = presentation(
        json!([{ "field": "summary", "presenter": "plain", "settings": { "max_chars": 40 }, "label": "none" }]),
    );
    governance::import_config(
        ctx,
        &Actor::testing_operator(),
        with_changes(ctx, &[(document, Some(valid.clone()))]).await,
        false,
    )
    .await
    .expect("imported");
    let exported =
        corlith_kernel::config_transfer::export_documents(ctx, &Actor::testing_operator())
            .await
            .expect("export");
    assert_eq!(exported.get(document), Some(&valid));
}

/// Forty-first review AH2 (exploit): an import of only some documents checked the documents
/// named and not the stored ones that depend on them — a subtype imported alone could drop a
/// field a stored presentation shows, which a full import of the same documents refuses. Every
/// check judges what the store will hold: refused, on the dry run and the import, naming the
/// presentation; dropping a field nothing names is still imported.
#[corlith_db::test]
async fn ah2_a_partial_import_checks_the_stored_documents_that_depend_on_it(db: Db) {
    use corlith_kernel::governance::ImportScope;
    let app = app(db).await;
    let ctx = app.context();
    reports(ctx).await;
    let card = "presentation.content.report.card";
    governance::import_config(
        ctx,
        &Actor::testing_operator(),
        with_changes(
            ctx,
            &[(
                card,
                Some(presentation(
                    json!([{ "field": "note", "presenter": "plain" }]),
                )),
            )],
        )
        .await,
        false,
    )
    .await
    .expect("a presentation that shows the note");
    let subtype = "subtype.content.report";
    let dropping = |field: &'static str| async move {
        let mut all: BTreeMap<String, Value> =
            corlith_kernel::config_transfer::export_documents(ctx, &Actor::testing_operator())
                .await
                .expect("export");
        let report = all.get_mut(subtype).expect("the subtype");
        let fields = report["fields"].as_array_mut().expect("fields");
        fields.retain(|definition| definition["name"] != field);
        with_changes(ctx, &[(subtype, Some(report.clone()))]).await
    };
    let only = ImportScope::Only(BTreeSet::from([subtype.to_owned()]));
    let stored = ctx.config.list("").await.expect("stored");
    let preview = governance::preview_import_in(
        ctx,
        &Actor::testing_operator(),
        dropping("note").await,
        &only,
    )
    .await
    .expect_err("the dry run refuses it");
    assert!(preview.to_string().contains(card), "{preview}");
    let refused = governance::import_config_in(
        ctx,
        &Actor::testing_operator(),
        dropping("note").await,
        false,
        &only,
    )
    .await
    .expect_err("the import refuses it");
    assert!(refused.to_string().contains(card), "{refused}");
    assert_eq!(ctx.config.list("").await.expect("stored"), stored);
    // The other direction: a field nothing names goes.
    governance::import_config_in(
        ctx,
        &Actor::testing_operator(),
        dropping("score").await,
        false,
        &only,
    )
    .await
    .expect("imported");
    let after = ctx.config.list("").await.expect("stored");
    assert!(
        after[subtype]["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .all(|definition| definition["name"] != "score")
    );
}

#[corlith_db::test]
async fn a_stored_document_that_is_not_valid_stops_the_start(db: Db) {
    let app = AppBuilder::testing(db.clone())
        .build()
        .await
        .expect("first start");
    let ctx = app.context();
    reports(ctx).await;
    // Fine: a document that no longer fits its subtype (a removed field) only logs.
    ctx.config
        .set(
            "presentation.content.report.card",
            &presentation(json!([{ "field": "removed_later", "presenter": "plain" }])),
        )
        .await
        .expect("stored");
    drop(app);
    let app = AppBuilder::testing(db.clone())
        .build()
        .await
        .expect("a document out of step with its subtype does not stop the start");
    // Fine too: a presenter that does not exist (a module removed it; here stored behind the
    // gate's back) only logs, and the field is not shown (eleventh review B13).
    app.context()
        .config
        .set(
            "presentation.content.report.card",
            &presentation(json!([{ "field": "summary", "presenter": "raw_html" }])),
        )
        .await
        .expect("stored");
    drop(app);
    let app = AppBuilder::testing(db.clone())
        .build()
        .await
        .expect("an unknown presenter does not stop the start");
    let ctx = app.context();
    let subtype = ctx
        .subtypes
        .get(&name("content"), &name("report"))
        .await
        .expect("subtype");
    let item = report(ctx, "Raw", true, json!({ "summary": "<b>s</b>" })).await;
    let anonymous = principal(ctx, None).await;
    let visible: BTreeSet<String> = subtype.fields.iter().map(|f| f.name.to_string()).collect();
    let tree = ctx
        .display
        .render(ctx, &anonymous, &item, &subtype, "card", &visible)
        .await
        .expect("renders");
    assert!(tree.items.is_empty(), "{tree:?}");
    // Not fine: a document that does not parse.
    ctx.config
        .set(
            "presentation.content.report.card",
            &json!({ "entity_type": "content", "subtype": "report", "name": "card", "label": "Card", "html": "<b>" }),
        )
        .await
        .expect("stored");
    drop(app);
    let Err(error) = AppBuilder::testing(db).build().await else {
        panic!("the start stops")
    };
    assert!(
        error
            .to_string()
            .contains("presentation.content.report.card"),
        "{error}"
    );
}

#[corlith_db::test]
async fn display_changes_go_through_the_gate_and_are_audited(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let subtype = reports(ctx).await;
    // `structure.administer` is the admin module's; at the kernel level the operator holds
    // full authority and a writer none of it.
    role(ctx, "writer", &["content.report.create"]).await;
    let writer = Actor::unattended(user(ctx, "wendy", &["writer"]).await.id);
    let builder = Actor::testing_operator();
    let mut card = Presentation::default_for(&subtype, &name("full"), ctx.display.registry());
    card.components = vec![Component {
        field: name("summary"),
        presenter: name("plain"),
        settings: json!({ "max_chars": 10 }),
        label: LabelPlacement::None,
        section: None,
    }];
    let error = display::save_presentation(ctx, &writer, card.clone())
        .await
        .expect_err("refused");
    assert!(matches!(error, Error::AccessDenied(_)), "{error}");
    display::save_presentation(ctx, &builder, card.clone())
        .await
        .expect("saved");
    let form = EntryForm::default_for(&subtype, &name("default"));
    display::save_entry_form(ctx, &builder, form)
        .await
        .expect("saved");
    for action in [PRESENTATION_UPDATE, ENTRY_FORM_UPDATE] {
        let page = audit_log(
            ctx,
            &AuditQuery {
                action: Some(action.name().to_owned()),
                // A new site stores how its first types are shown.
                search: Some("report".to_owned()),
                limit: 10,
                ..AuditQuery::default()
            },
        )
        .await
        .expect("audit");
        assert_eq!(page.total, 1, "{action}");
    }
    // The stored presentation is what renders now.
    let item = report(
        ctx,
        "A long title",
        true,
        json!({ "summary": "a summary longer than ten", "note": "n" }),
    )
    .await;
    let anonymous = principal(ctx, None).await;
    let visible: BTreeSet<String> = subtype.fields.iter().map(|f| f.name.to_string()).collect();
    let tree = ctx
        .display
        .render(ctx, &anonymous, &item, &subtype, "full", &visible)
        .await
        .expect("renders");
    let fields: Vec<_> = tree.items.iter().flat_map(|item| item.fields()).collect();
    assert_eq!(fields[0].field, "summary");
    assert!(matches!(&fields[0].values[0], Node::Text { text, .. } if text.ends_with('\u{2026}')));
    // A rename moves the documents; a delete removes them.
    corlith_kernel::subtype_rename::rename_subtype(
        ctx,
        &Actor::testing_operator(),
        &name("content"),
        &name("report"),
        name("dossier"),
    )
    .await
    .expect("renamed");
    assert!(
        ctx.config
            .get(&card.document_name())
            .await
            .expect("read")
            .is_none()
    );
    let moved = ctx
        .config
        .get("presentation.content.dossier.full")
        .await
        .expect("read")
        .expect("moved");
    assert_eq!(moved["subtype"], "dossier");
    ctx.entities.delete(item.id).await.expect("emptied");
    ctx.entity_access
        .delete_subtype(
            &Actor::testing_operator(),
            &name("content"),
            &name("dossier"),
        )
        .await
        .expect("deleted");
    assert!(
        ctx.config
            .list("presentation.content.dossier.")
            .await
            .expect("list")
            .is_empty()
    );
}

#[corlith_db::test]
async fn references_show_only_items_the_viewer_may_view(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let subtype = reports(ctx).await;
    let draft = report(
        ctx,
        "Unpublished draft title",
        false,
        json!({ "summary": "s" }),
    )
    .await;
    let public = report(ctx, "Public one", true, json!({ "summary": "s" })).await;
    let item = report(
        ctx,
        "Linking",
        true,
        json!({ "summary": "s", "related": draft.id.to_string() }),
    )
    .await;
    let other = report(
        ctx,
        "Linking too",
        true,
        json!({ "summary": "s", "related": public.id.to_string() }),
    )
    .await;
    let anonymous = principal(ctx, None).await;
    let all: BTreeSet<String> = subtype.fields.iter().map(|f| f.name.to_string()).collect();
    let hidden = ctx
        .display
        .render(ctx, &anonymous, &item, &subtype, "full", &all)
        .await
        .expect("renders");
    assert!(!json_of(&hidden).contains("Unpublished draft title"));
    assert!(!hidden.field_names().contains(&"related"));
    let shown = ctx
        .display
        .render(ctx, &anonymous, &other, &subtype, "full", &all)
        .await
        .expect("renders");
    assert!(
        shown
            .nodes()
            .any(|node| matches!(node, Node::Item { title, .. } if title == "Public one"))
    );
    let urls = display::item_urls(ctx, &display::linked_items(&shown))
        .await
        .expect("urls");
    assert_eq!(
        urls.get(&public.id.to_string()),
        Some(&json!(format!("/content/{}", public.id)))
    );
}
