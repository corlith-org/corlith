//! Exploit tests for the eleventh security review, through HTTP, on every backend: field
//! access as a confidentiality boundary on term pages, the references page and edit forms,
//! and presentations that send only what they show.

mod common;

use axum::http::Method;
use common::*;
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_entity::{Entity, EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_kernel::AppContext;
use corlith_kernel::governance::Actor;
use serde_json::{Value, json};

/// Field access: `fields` of `subtype` are hidden from everyone but administrators.
fn hide_from_all_but_admins(ctx: &AppContext, subtype: &str, fields: &'static [&'static str]) {
    ctx.hooks.register(
        format!("entity.content.{subtype}.view_fields"),
        "probe",
        0,
        handler_fn(move |payload: Value| async move {
            Ok(if payload["principal_class"] == json!("administrator") {
                json!({})
            } else {
                json!({ "hidden": fields })
            })
        }),
    );
}

async fn create(ctx: &AppContext, entity_type: &str, subtype: &str, data: EntityData) -> Entity {
    ctx.entities
        .create(
            NewEntity::new(name(entity_type), name(subtype), data),
            RevisionMeta::default(),
        )
        .await
        .expect("created")
}

// -- B3 -------------------------------------------------------------------------------------

/// B3: a term page selected and counted items through a term field that field access hid,
/// so anonymous visitors learned every item's hidden terms; the references page named the
/// hidden field and its item too.
#[corlith_db::test]
async fn b3_listings_do_not_select_or_count_on_hidden_fields(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    corlith_kernel::terms::create_set(ctx, &Actor::testing_operator(), name("flags"), "Flags", "")
        .await
        .expect("set");
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("story"), "Story").with_field(
                FieldDefinition::new(name("internal_tags"), "Flags", name("entity_reference"))
                    .cardinality(corlith_entity::Cardinality::Unlimited)
                    .settings(json!({ "target_type": "term", "target_subtypes": ["flags"] })),
            ),
        )
        .await
        .expect("subtype");
    hide_from_all_but_admins(ctx, "story", &["internal_tags"]);
    let hold = create(
        ctx,
        "term",
        "flags",
        EntityData::new("legal-hold").published(true),
    )
    .await;
    let mut data = EntityData::new("Quarterly figures").published(true);
    data.fields
        .insert("internal_tags".to_owned(), json!([hold.id.to_string()]));
    let item = create(ctx, "content", "story", data).await;

    let mut anonymous = visitor(&app).await;
    let term_page = page(&mut anonymous, &format!("/term/{}", hold.id), "Site/Term").await;
    assert_eq!(
        term_page.props["items"]["total"],
        json!(0),
        "B3: the term page counted an item through a hidden field"
    );
    let everything = serde_json::to_string(&term_page.props).expect("json");
    assert!(
        !everything.contains(&item.id.to_string()),
        "B3: the term page listed an item through a hidden field"
    );

    role(
        ctx,
        "staff",
        &[
            "admin.access",
            "content.view_published",
            "term.view_published",
        ],
    )
    .await;
    user(ctx, "staff1", &["staff"]).await;
    let mut staff = login(&app, "staff1").await;
    let references = page(
        &mut staff,
        &format!("/admin/content/term/{}/references", hold.id),
        "Admin/Content/References",
    )
    .await;
    assert_eq!(
        references.props["referrers"],
        json!([]),
        "B3: the references page named an item through a hidden field"
    );
    assert_eq!(references.props["hidden"], json!(1));
}

// -- B5 -------------------------------------------------------------------------------------

/// B5: the edit form showed (and offered) a field the editor's field access hid, and a save
/// overwrote it.
#[corlith_db::test]
async fn b5_the_edit_form_neither_shows_nor_overwrites_a_hidden_field(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("dossier"), "Dossier")
                .with_field(FieldDefinition::new(
                    name("summary"),
                    "Summary",
                    name("text"),
                ))
                .with_field(FieldDefinition::new(
                    name("salary_band"),
                    "Salary band",
                    name("text"),
                )),
        )
        .await
        .expect("subtype");
    hide_from_all_but_admins(ctx, "dossier", &["salary_band"]);
    role(
        ctx,
        "editor",
        &[
            "admin.access",
            "content.view_published",
            "content.dossier.edit_any",
        ],
    )
    .await;
    user(ctx, "eddie", &["editor"]).await;
    let mut data = EntityData::new("Dossier").published(true);
    data.fields.insert("summary".to_owned(), json!("S"));
    data.fields
        .insert("salary_band".to_owned(), json!("swordfish"));
    let item = create(ctx, "content", "dossier", data).await;

    let mut eddie = login(&app, "eddie").await;
    let edit_path = format!("/admin/content/content/{}/edit", item.id);
    let form = page(&mut eddie, &edit_path, "Admin/Content/Form").await;
    let everything = serde_json::to_string(&form.props).expect("json");
    assert!(
        !everything.contains("swordfish"),
        "B5: the edit form showed a hidden field: {everything}"
    );
    let offered: Vec<&str> = form.props["entry_form"]["components"]
        .as_array()
        .expect("components")
        .iter()
        .filter_map(|component| component["field"].as_str())
        .collect();
    assert!(
        !offered.contains(&"salary_band"),
        "B5: the edit form offered a hidden field: {offered:?}"
    );
    assert!(form.props["entity"]["fields"].get("salary_band").is_none());
    let revision = form.props["entity"]["revision_id"].clone();
    let response = send(
        &mut eddie,
        Method::PUT,
        &format!("/admin/content/content/{}", item.id),
        json!({
            "title": "Dossier",
            "published": true,
            "revision_id": revision,
            "fields": { "summary": "S2", "salary_band": "overwritten" },
        }),
        &edit_path,
    )
    .await;
    assert!(
        response.status.is_redirection(),
        "{}: {}",
        response.status,
        response.text()
    );
    let stored = ctx.entities.get_raw(item.id).await.expect("stored");
    assert_eq!(
        stored.fields["salary_band"],
        json!("swordfish"),
        "B5: a hidden field was overwritten"
    );
    assert_eq!(stored.fields["summary"], json!("S2"));
}

// -- B6 -------------------------------------------------------------------------------------

/// B6: a field hidden in a presentation was hidden only on screen: the page's props carried
/// its source, its rendered text (`formatted`, `teasers`) and its files.
#[corlith_db::test]
async fn b6_a_field_hidden_in_a_presentation_is_in_no_page_prop(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("report"), "Report")
                .with_field(FieldDefinition::new(
                    name("summary"),
                    "Summary",
                    name("text"),
                ))
                .with_field(FieldDefinition::new(
                    name("editor_notes"),
                    "Editor notes",
                    name("formatted_text"),
                )),
        )
        .await
        .expect("subtype");
    for presentation in ["full", "summary"] {
        ctx.config
            .set(
                &format!("presentation.content.report.{presentation}"),
                &json!({
                    "entity_type": "content", "subtype": "report", "name": presentation,
                    "label": presentation, "hidden": ["editor_notes"],
                }),
            )
            .await
            .expect("stored");
    }
    let mut data = EntityData::new("Annual report").published(true);
    data.fields.insert("summary".to_owned(), json!("All well"));
    data.fields.insert(
        "editor_notes".to_owned(),
        json!({ "value": "swordfish", "format": "plain" }),
    );
    let item = corlith_kernel::text::as_site(ctx.entities.create(
        NewEntity::new(name("content"), name("report"), data),
        RevisionMeta::default(),
    ))
    .await
    .expect("report");

    let mut anonymous = visitor(&app).await;
    let shown = page(
        &mut anonymous,
        &format!("/content/{}", item.id),
        "Site/Entity",
    )
    .await;
    let everything = serde_json::to_string(&shown.props).expect("json");
    assert!(
        everything.contains("All well"),
        "the shown field is there: {everything}"
    );
    assert!(
        !everything.contains("swordfish"),
        "B6: a field hidden in the presentation is in the page props: {everything}"
    );
    let home = page(&mut anonymous, "/", "Site/Home").await;
    let everything = serde_json::to_string(&home.props).expect("json");
    assert!(
        !everything.contains("swordfish"),
        "B6: the front page carries a field its presentation hides: {everything}"
    );
}
