//! The Page Designer through HTTP, on every backend: who gets the page; that a save touches the
//! designed field alone; that a draft and an item changed by someone else meanwhile are never
//! overwritten; and that without `design.use` only content changes.

mod common;
#[allow(dead_code)]
mod common_picture;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::{Entity, EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_http::testing::{TestClient, TestResponse, json_request};
use corlith_kernel::governance::Actor;
use corlith_kernel::language::{self, Direction, Language, LanguageSettings, translation};
use corlith_kernel::{App, AppContext, EntityEdit};
use serde_json::{Value, json};

/// A `page` subtype whose `body` can be designed, with an ordinary composition beside it.
async fn pages(ctx: &AppContext) {
    let field = |field: &str, kind: &str| FieldDefinition::new(name(field), field, name(kind));
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("landing"), "Landing page")
                .with_field(field("summary", "text"))
                .with_field(field("plain", "composition"))
                .with_field(
                    field("body", "composition")
                        .per_language(true)
                        .settings(json!({ "design": true })),
                ),
        )
        .await
        .expect("subtype");
}

async fn editor(app: &App, username: &str) -> TestClient {
    let ctx = app.context();
    if ctx.roles.get("editor").await.is_err() {
        role(
            ctx,
            "editor",
            &[
                "admin.access",
                "content.landing.edit_any",
                "content.view_published",
                "content.view_unpublished",
            ],
        )
        .await;
    }
    user(ctx, username, &["editor"]).await;
    login(app, username).await
}

fn designed(words: &str) -> Value {
    json!({
        "parts": [{ "kind": "box", "id": "b", "parts": [{ "kind": "paragraph", "id": "p", "text": [{ "text": words }] }] }],
        "design": { "version": 1, "parts": { "b": { "name": "Opening" } } },
    })
}

async fn landing(ctx: &AppContext, body: Value) -> Entity {
    corlith_kernel::text::as_site(
        ctx.entities.create(
            NewEntity::new(
                name("content"),
                name("landing"),
                EntityData::new("Bakery")
                    .published(true)
                    .field("summary", json!("Bread"))
                    .field("body", body),
            ),
            RevisionMeta::default(),
        ),
    )
    .await
    .expect("item")
}

fn address(item: &Entity) -> String {
    format!("/admin/content/content/{}/design", item.id)
}

fn sent(item: &Entity, value: Value) -> Value {
    json!({ "field": "body", "value": value, "revision_id": item.latest_revision_id() })
}

fn published(item: &Entity, value: Value) -> Value {
    let mut out = sent(item, value);
    out["published"] = json!(true);
    out
}

async fn opened(client: &mut TestClient, item: &Entity) -> Value {
    let response = client.inertia_get(&address(item)).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let page = response.page();
    assert_eq!(page.component, "Admin/Design/Edit");
    Value::Object(page.props)
}

/// Save (or throw away) a draft from a window that has seen the last one.
async fn drafted(client: &mut TestClient, item: &Entity, path: &str, body: &Value) -> TestResponse {
    let mut body = body.clone();
    body["saved_at"] = opened(client, item).await["draft_saved_at"].clone();
    client.post_json(path, &body).await
}

async fn latest(ctx: &AppContext, item: &Entity) -> Entity {
    ctx.entities.get_raw(item.id).await.expect("item")
}

#[corlith_db::test]
async fn the_page_opens_for_who_may_edit_the_item_and_only_a_field_with_a_design(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    let item = landing(ctx, designed("Fresh bread")).await;
    admin(ctx).await;
    let mut admin = login(&app, "root").await;
    let props = opened(&mut admin, &item).await;
    assert_eq!(props["field"], "body");
    assert_eq!(props["value"], designed("Fresh bread"));
    assert_eq!(props["revision_id"], json!(item.latest_revision_id()));
    assert_eq!(props["working_copy"], Value::Null);
    assert_eq!(props["followed"], Value::Null);
    assert_eq!(props["may"]["design"], json!(true));
    assert_eq!(props["text"]["marks"]["strong"], json!(true));
    assert_eq!(
        props["site_styles"]["devices"],
        json!([{ "name": "tablet", "max": 1024 }, { "name": "phone", "max": 767 }])
    );
    // The shared prop with the site's name is not covered.
    assert!(props["site"]["name"].is_string());
    let kinds: Vec<&str> = props["offered"]
        .as_array()
        .expect("list")
        .iter()
        .filter_map(|part| part["kind"].as_str())
        .collect();
    assert!(kinds.contains(&"box") && kinds.contains(&"paragraph") && !kinds.contains(&"piece"));

    // The content form says which of its fields can be designed.
    let form = admin
        .inertia_get(&format!("/admin/content/content/{}/edit", item.id))
        .await
        .page()
        .props;
    assert_eq!(form["composition"]["body"]["design"], json!(true));
    assert_eq!(form["composition"]["plain"]["design"], json!(false));

    let plain = admin
        .inertia_get(&format!("{}?field=plain", address(&item)))
        .await;
    assert_eq!(plain.status, StatusCode::NOT_FOUND);
    // Without `design.use` it opens for content only; without a right to edit, not at all.
    let mut words = editor(&app, "words").await;
    assert_eq!(
        opened(&mut words, &item).await["may"]["design"],
        json!(false)
    );
    role(ctx, "reader", &["admin.access", "content.view_published"]).await;
    user(ctx, "reader", &["reader"]).await;
    let mut reader = login(&app, "reader").await;
    for response in [
        reader.inertia_get(&address(&item)).await,
        reader
            .post_json(&address(&item), &published(&item, designed("Mine")))
            .await,
        reader
            .post_json(
                &format!("{}/working-copy", address(&item)),
                &sent(&item, designed("Mine")),
            )
            .await,
    ] {
        assert!(
            matches!(
                response.status,
                StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
            ),
            "{}",
            response.status
        );
    }
    assert_eq!(
        latest(ctx, &item).await.fields["body"],
        designed("Fresh bread")
    );
}

#[corlith_db::test]
async fn publishing_changes_the_field_alone_over_the_version_it_was_made_from(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    let item = landing(ctx, designed("One")).await;
    admin(ctx).await;
    let mut admin = login(&app, "root").await;
    let forged = admin
        .send_without_xsrf(json_request(
            Method::POST,
            &address(&item),
            &published(&item, designed("Forged")),
        ))
        .await;
    assert!(forged.status.is_client_error(), "{}", forged.status);

    let answer = admin
        .post_json(&address(&item), &published(&item, designed("Two")))
        .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    let now = latest(ctx, &item).await;
    assert_eq!(now.fields["body"], designed("Two"));
    assert_eq!(
        (now.title.as_str(), &now.fields["summary"]),
        ("Bakery", &json!("Bread"))
    );
    assert_eq!(
        answer.json()["revision_id"],
        json!(now.latest_revision_id())
    );
    assert_eq!(answer.json()["published"], json!(true));

    // From the first version still: a second editor's save never goes over this one.
    let late = admin
        .post_json(&address(&item), &published(&item, designed("Three")))
        .await;
    assert_eq!(late.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        late.json()["error"]["fields"]["revision_id"].is_array(),
        "{}",
        late.text()
    );
    assert_eq!(latest(ctx, &item).await.fields["body"], designed("Two"));

    // What a save would refuse is refused, with the field's name.
    let bad = admin
        .post_json(
            &address(&item),
            &published(&now, json!({ "parts": [{ "kind": "html", "id": "x" }] })),
        )
        .await;
    assert_eq!(
        bad.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        bad.text()
    );
    assert!(
        bad.json()["error"]["fields"]["fields.body"].is_array(),
        "{}",
        bad.text()
    );
}

#[corlith_db::test]
async fn a_draft_keeps_what_was_changed_in_the_form_and_what_someone_else_saved(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    let item = landing(ctx, designed("One")).await;
    let base = format!("/admin/content/content/{}", item.id);
    let drafts = format!("{}/working-copy", address(&item));
    admin(ctx).await;
    let mut admin = login(&app, "root").await;
    // The title is being changed in the content form.
    let form = drafted(&mut admin, &item, &format!("{base}/working-copy"), &json!({ "title": "New title", "published": true, "fields": { "summary": "Bread", "body": designed("One") }, "revision_id": item.latest_revision_id(), "entry_form": "default" }),
        )
        .await;
    assert_eq!(form.status, StatusCode::OK, "{}", form.text());
    // That is no draft of the design.
    assert_eq!(opened(&mut admin, &item).await["working_copy"], Value::Null);
    let answer = drafted(&mut admin, &item, &drafts, &sent(&item, designed("Two"))).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    assert_eq!(answer.json()["conflict"], json!(false));
    assert!(answer.json()["saved_at"].is_string());
    let props = opened(&mut admin, &item).await;
    assert_eq!(props["value"], designed("One"));
    assert_eq!(props["working_copy"]["value"], designed("Two"));
    let preview = admin.inertia_get(&format!("{base}/preview")).await;
    assert_eq!(preview.page().props["entity"]["title"], "New title");
    assert!(preview.text().contains("Two"));

    // Someone else saves another summary meanwhile.
    let mut theirs = item.fields.clone();
    theirs.insert("summary".to_owned(), json!("Cakes"));
    let mut data = EntityData::new("Bakery").published(true);
    data.fields = theirs;
    corlith_kernel::text::as_site(ctx.entities.update(
        item.id,
        item.latest_revision_id(),
        data,
        RevisionMeta::default(),
    ))
    .await
    .expect("their save");
    let told = drafted(&mut admin, &item, &drafts, &sent(&item, designed("Three"))).await;
    assert_eq!(told.json()["conflict"], json!(true), "{}", told.text());
    assert_eq!(
        opened(&mut admin, &item).await["working_copy"]["conflict"],
        json!(true)
    );
    // Continued over their version: their summary stays, and so do both of this account's changes.
    let now = latest(ctx, &item).await;
    let answer = drafted(&mut admin, &item, &drafts, &sent(&now, designed("Four"))).await;
    assert_eq!(answer.json()["conflict"], json!(false), "{}", answer.text());
    let form = admin
        .inertia_get(&format!("{base}/edit"))
        .await
        .page()
        .props;
    let draft = &form["working_copy"]["draft"];
    assert_eq!(draft["title"], "New title");
    assert_eq!(draft["fields"]["summary"], "Cakes");
    assert_eq!(draft["fields"]["body"], designed("Four"));

    // Published: the design is done with, the title is still a draft.
    let answer = drafted(
        &mut admin,
        &item,
        &address(&item),
        &published(&now, designed("Four")),
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    let now = latest(ctx, &item).await;
    assert_eq!(
        (now.title.as_str(), &now.fields["summary"]),
        ("Bakery", &json!("Cakes"))
    );
    let form = admin
        .inertia_get(&format!("{base}/edit"))
        .await
        .page()
        .props;
    assert_eq!(form["working_copy"]["draft"]["title"], "New title");
    assert_eq!(form["working_copy"]["conflict"], json!(false));
    assert_eq!(opened(&mut admin, &item).await["working_copy"], Value::Null);
}

#[corlith_db::test]
async fn discarding_takes_the_design_out_of_the_draft_and_an_empty_draft_goes(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    let item = landing(ctx, designed("One")).await;
    let base = format!("/admin/content/content/{}", item.id);
    let drafts = format!("{}/working-copy", address(&item));
    admin(ctx).await;
    let mut admin = login(&app, "root").await;
    let field = json!({ "field": "body" });
    drafted(&mut admin, &item, &drafts, &sent(&item, designed("Two"))).await;
    let gone = drafted(&mut admin, &item, &format!("{drafts}/discard"), &field).await;
    assert_eq!(
        gone.json(),
        json!({ "discarded": true, "draft_saved_at": null }),
        "{}",
        gone.text()
    );
    let form = admin
        .inertia_get(&format!("{base}/edit"))
        .await
        .page()
        .props;
    assert_eq!(form["working_copy"], Value::Null);
    let none = drafted(&mut admin, &item, &format!("{drafts}/discard"), &field).await;
    assert_eq!(
        none.json(),
        json!({ "discarded": false, "draft_saved_at": null })
    );
    // Undone back to the stored page: no draft is left either.
    drafted(&mut admin, &item, &drafts, &sent(&item, designed("Two"))).await;
    drafted(&mut admin, &item, &drafts, &sent(&item, designed("One"))).await;
    let form = admin
        .inertia_get(&format!("{base}/edit"))
        .await
        .page()
        .props;
    assert_eq!(form["working_copy"], Value::Null);
    // A preview is of a copy: asked for, one is kept that says nothing new, and never offered.
    let mut kept = sent(&item, designed("One"));
    kept["keep"] = json!(true);
    let answer = drafted(&mut admin, &item, &drafts, &kept).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    let preview = admin.inertia_get(&format!("{base}/preview")).await;
    assert_eq!(preview.status, StatusCode::OK, "{}", preview.text());
    let form = admin
        .inertia_get(&format!("{base}/edit"))
        .await
        .page()
        .props;
    assert_eq!(form["working_copy"], Value::Null);
    // With a title changed in the form, that stays.
    drafted(&mut admin, &item, &format!("{base}/working-copy"), &json!({ "title": "New title", "published": true, "fields": { "summary": "Bread", "body": designed("Two") }, "revision_id": item.latest_revision_id() }),
        )
        .await;
    drafted(&mut admin, &item, &format!("{drafts}/discard"), &field).await;
    let form = admin
        .inertia_get(&format!("{base}/edit"))
        .await
        .page()
        .props;
    assert_eq!(form["working_copy"]["draft"]["title"], "New title");
    assert_eq!(
        form["working_copy"]["draft"]["fields"]["body"],
        designed("One")
    );
}

#[corlith_db::test]
async fn without_design_use_only_content_changes(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    let item = landing(ctx, designed("One")).await;
    let mut words = editor(&app, "words").await;
    let mut renamed = designed("One");
    renamed["design"]["parts"]["b"]["name"] = json!("Other");
    let mut moved = designed("One");
    let inside = moved["parts"][0]["parts"][0].take();
    moved["parts"][0]["parts"] = json!([]);
    moved["parts"].as_array_mut().expect("parts").push(inside);
    for refused in [renamed, moved, json!({ "parts": "none" })] {
        for path in [address(&item), format!("{}/working-copy", address(&item))] {
            let mut body = sent(&item, refused.clone());
            if path == address(&item) {
                body["published"] = json!(true);
            }
            let answer = words.post_json(&path, &body).await;
            assert_eq!(
                answer.status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "{path} {refused}"
            );
            assert!(
                answer.json()["error"]["fields"]["fields.body"].is_array(),
                "{}",
                answer.text()
            );
        }
    }
    let answer = words
        .post_json(&address(&item), &published(&item, designed("Two")))
        .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    assert_eq!(latest(ctx, &item).await.fields["body"], designed("Two"));
}

#[corlith_db::test]
async fn a_translation_shows_the_originals_design_and_is_saved_as_one(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let mut settings = LanguageSettings::default();
    settings.languages.push(Language {
        code: "ar".into(),
        name: "العربية".into(),
        direction: Direction::Rtl,
        enabled: true,
        prefix: None,
        domain: None,
    });
    language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("languages");
    pages(ctx).await;
    let item = landing(ctx, designed("One")).await;
    let account = admin(ctx).await;
    let principal = ctx
        .access
        .principal_for(Some(account.id))
        .await
        .expect("principal");
    let mut follows = designed("واحد");
    follows["design"] = json!({ "version": 1, "follow": true });
    let Value::Object(fields) = json!({ "body": follows }) else {
        unreachable!("an object")
    };
    let edit = EntityEdit {
        title: "مخبز".to_owned(),
        published: true,
        fields,
    };
    let arabic = translation::add(ctx, &principal, item.id, "ar", None, edit)
        .await
        .expect("translation");
    let mut root = login(&app, "root").await;
    let props = opened(&mut root, &arabic).await;
    assert_eq!(props["item"]["language"], "ar");
    assert_eq!(props["followed"], designed("One")["design"]);
    follows["parts"][0]["parts"][0]["text"][0]["text"] = json!("اثنان");
    let answer = root
        .post_json(&address(&arabic), &published(&arabic, follows.clone()))
        .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    let now = latest(ctx, &arabic).await;
    assert_eq!(now.fields["body"], follows);
    assert_eq!(now.translation_of, Some(item.id));
    assert_eq!(latest(ctx, &item).await.fields["body"], designed("One"));
}

/// A small text file of `client`'s own, private: only who may see what shows it may see it.
async fn uploaded(client: &mut TestClient, words: &str) -> String {
    let body = format!(
        "--b\r\nContent-Disposition: form-data; name=\"visibility\"\r\n\r\nprivate\r\n\
         --b\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{words}.txt\"\r\n\
         Content-Type: text/plain\r\n\r\n{words}\r\n--b--\r\n"
    );
    let request = corlith_http::testing::request(Method::POST, "/admin/media")
        .header("content-type", "multipart/form-data; boundary=b")
        .header("accept", "application/json")
        .body(axum::body::Body::from(body))
        .expect("request");
    let answer = client.send(request).await;
    assert!(answer.status.is_success(), "{}", answer.text());
    answer.json()["file"]["id"].as_str().expect("id").to_owned()
}

#[corlith_db::test]
async fn the_canvas_gets_the_files_of_the_page_and_of_the_draft_and_no_others(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let (shown, drafted, other) = (
        uploaded(&mut root, "shown").await,
        uploaded(&mut root, "drafted").await,
        uploaded(&mut root, "other").await,
    );
    let with = |file: &str| json!({ "parts": [{ "kind": "file", "id": "f", "file": file }] });
    let item = landing(ctx, with(&shown)).await;
    let props = opened(&mut root, &item).await;
    let files = &props["canvas"]["files"];
    assert_eq!(files[&shown]["filename"], "shown.txt");
    // Round the page is what a visitor gets, not what this account does.
    let round = &props["canvas"]["round"];
    assert_eq!(round["layout"]["breadcrumbs"][0]["title"], "Home");
    assert_eq!(round["layout"]["breadcrumbs"][1]["title"], item.title);
    assert_eq!(round["owner"], Value::Null);
    assert!(round["created_at"].is_string() && round["subtype"].is_string());
    assert_eq!(files.as_object().map(serde_json::Map::len), Some(1));

    let answer = root
        .post_json(
            &format!("{}/working-copy", address(&item)),
            &sent(&item, with(&drafted)),
        )
        .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    let props = opened(&mut root, &item).await;
    let files = &props["canvas"]["files"];
    assert!(files[&shown].is_object() && files[&drafted].is_object());
    assert!(files.get(&other).is_none());

    // Someone else has the item's files, and nothing of this account's draft.
    let mut words = editor(&app, "words").await;
    let props = opened(&mut words, &item).await;
    let files = &props["canvas"]["files"];
    assert!(files[&shown].is_object());
    assert_eq!(files.as_object().map(serde_json::Map::len), Some(1));
}

#[corlith_db::test]
async fn a_design_of_a_newer_version_is_never_saved_over(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    let item = landing(ctx, designed("One")).await;
    // As a newer Corlith left it.
    let mut newer = designed("One");
    newer["design"] = json!({ "version": 99, "something": "new" });
    let mut fields = item.fields.clone();
    fields.insert("body".to_owned(), newer.clone());
    ctx.db
        .execute(
            &Query::update()
                .table("entities")
                .value("fields", Value::Object(fields))
                .and_where(Expr::col("id").eq(item.id))
                .to_owned(),
        )
        .await
        .expect("stored");
    let item = latest(ctx, &item).await;
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    for (path, body) in [
        (address(&item), published(&item, designed("Two"))),
        (
            format!("{}/working-copy", address(&item)),
            sent(&item, designed("Two")),
        ),
    ] {
        let answer = root.post_json(&path, &body).await;
        assert_eq!(answer.status, StatusCode::UNPROCESSABLE_ENTITY, "{path}");
        assert!(
            answer.json()["error"]["fields"]["fields.body"].is_array(),
            "{}",
            answer.text()
        );
    }
    assert_eq!(latest(ctx, &item).await.fields["body"], newer);
}

#[corlith_db::test]
async fn saved_versions_are_listed_read_and_brought_back(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    let item = landing(ctx, designed("One")).await;
    let other = landing(ctx, designed("Elsewhere")).await;
    admin(ctx).await;
    let mut admin = login(&app, "root").await;
    let answer = admin
        .post_json(&address(&item), &published(&item, designed("Two")))
        .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    let list = format!("{}/revisions?field=body", address(&item));
    let revisions = admin.get(&list).await.json()["revisions"].clone();
    let revisions = revisions.as_array().expect("a list");
    assert_eq!(revisions.len(), 2, "{revisions:?}");
    assert_eq!(revisions[0]["current"], json!(true));
    assert_eq!(revisions[0]["author"], "root");
    assert_eq!(revisions[1]["current"], json!(false));
    assert_eq!(revisions[1]["pending"], json!(false));
    let one = |id: &Value| {
        format!(
            "{}/revisions/{}?field=body",
            address(&item),
            id.as_str().expect("id")
        )
    };
    let first = admin.get(&one(&revisions[1]["id"])).await;
    assert_eq!(
        first.json(),
        json!({ "value": designed("One"), "followed": null })
    );
    // Neither another item's version, nor another field, nor for who may not edit.
    let theirs = admin.get(&one(&json!(other.latest_revision_id()))).await;
    assert_eq!(theirs.status, StatusCode::NOT_FOUND);
    let plain = admin
        .get(&format!("{}/revisions?field=plain", address(&item)))
        .await;
    assert_eq!(plain.status, StatusCode::NOT_FOUND);
    role(ctx, "reader", &["admin.access", "content.view_published"]).await;
    user(ctx, "reader", &["reader"]).await;
    let mut reader = login(&app, "reader").await;
    for path in [list.clone(), one(&revisions[1]["id"])] {
        let refused = reader.get(&path).await.status;
        assert!(
            matches!(refused, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
            "{path}: {refused}"
        );
    }
    // Brought back by an ordinary save.
    let now = latest(ctx, &item).await;
    let answer = admin
        .post_json(
            &address(&item),
            &published(&now, first.json()["value"].clone()),
        )
        .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    assert_eq!(latest(ctx, &item).await.fields["body"], designed("One"));
}

#[corlith_db::test]
async fn site_styles_are_saved_over_what_was_seen_only_and_by_who_may(db: Db) {
    const PATH: &str = "/admin/design/site-styles";
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    let item = landing(ctx, designed("One")).await;
    admin(ctx).await;
    let mut admin = login(&app, "root").await;
    let props = opened(&mut admin, &item).await;
    assert_eq!(props["may"]["site_styles"], json!(true));
    let before = props["site_styles"].clone();
    let mut wanted = before.clone();
    wanted["colours"] =
        json!([{ "name": "brand", "title": "Brand", "colour": { "hex": "#123456" } }]);
    let body = json!({ "value": wanted, "before": before });

    let mut words = editor(&app, "words").await;
    assert_eq!(
        opened(&mut words, &item).await["may"]["site_styles"],
        json!(false)
    );
    assert_eq!(
        words.post_json(PATH, &body).await.status,
        StatusCode::FORBIDDEN
    );
    let answer = admin.post_json(PATH, &body).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    assert!(answer.json()["saved_at"].is_string());
    let props = opened(&mut admin, &item).await;
    assert_eq!(props["site_styles"], wanted);
    // The canvas has the site's sheet, after the theme's.
    let sheet = props["canvas"]["sheets"]
        .as_array()
        .and_then(|sheets| sheets.last()?.as_str().map(str::to_owned))
        .expect("the site's sheet");
    let css = admin.get(&sheet).await;
    assert!(css.text().contains("--corlith-colour-brand:#123456"));

    // From what is not stored any more.
    let late = admin.post_json(PATH, &body).await;
    assert_eq!(late.status, StatusCode::CONFLICT, "{}", late.text());
    let mut bad = wanted.clone();
    bad["colours"][0]["colour"]["hex"] = json!("red");
    let refused = admin
        .post_json(PATH, &json!({ "value": bad, "before": wanted }))
        .await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        refused.json()["error"]["fields"]["colours.brand"].is_array(),
        "{}",
        refused.text()
    );
}

fn copied(words: &str) -> Value {
    json!({
        "corlith": "parts", "version": 1, "site": "http://localhost",
        "parts": [{ "kind": "paragraph", "id": "p", "text": [{ "text": words }] }],
        "design": { "p": { "name": "Opening" } },
    })
}

const STARTERS: &str = "/admin/design/starters";

async fn starters_of(client: &mut TestClient) -> Vec<Value> {
    let answer = client.get(STARTERS).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    answer.json()["starters"].as_array().expect("list").clone()
}

#[corlith_db::test]
async fn sections_are_kept_named_brought_and_removed(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let kept = root
        .post_json(
            STARTERS,
            &json!({ "for": "section", "name": "  Our   opening ", "category": "Top", "value": copied("Bread") }),
        )
        .await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.text());
    let kept = kept.json();
    assert_eq!(kept["name"], "Our opening");
    let id = kept["id"].as_str().expect("id").to_owned();
    assert_eq!(starters_of(&mut root).await, vec![kept.clone()]);
    let one = root.get(&format!("{STARTERS}/{id}")).await.json();
    assert_eq!(one["value"], copied("Bread"));
    assert_eq!(one["about"], kept);

    let renamed = root
        .post_json(&format!("{STARTERS}/{id}"), &json!({ "name": "Doors" }))
        .await;
    assert_eq!(renamed.status, StatusCode::OK, "{}", renamed.text());
    let [now] = &starters_of(&mut root).await[..] else {
        panic!("one")
    };
    assert_eq!(
        (&now["name"], &now["category"]),
        (&json!("Doors"), &json!(""))
    );

    let gone = root
        .post_json(&format!("{STARTERS}/{id}/delete"), &json!({}))
        .await;
    assert_eq!(gone.json(), json!({ "removed": true }));
    assert!(starters_of(&mut root).await.is_empty());
    let after = root.get(&format!("{STARTERS}/{id}")).await;
    assert_eq!(after.status, StatusCode::NOT_FOUND);
}

#[corlith_db::test]
async fn a_kind_has_one_usual_look_and_it_keeps_its_name(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let look = |name: &str| json!({ "for": "default", "name": "button", "value": { "corlith": "look", "version": 1, "site": "x", "look": { "shared": [name] } } });
    let first = root.post_json(STARTERS, &look("calm")).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.text());
    let second = root.post_json(STARTERS, &look("loud")).await.json();
    assert_eq!(second["id"], first.json()["id"]);
    assert_eq!(starters_of(&mut root).await.len(), 1);
    let id = second["id"].as_str().expect("id");
    let renamed = root
        .post_json(&format!("{STARTERS}/{id}"), &json!({ "name": "image" }))
        .await;
    assert_eq!(renamed.status, StatusCode::NOT_FOUND);
    pages(ctx).await;
    let item = landing(ctx, designed("One")).await;
    let props = opened(&mut root, &item).await;
    assert_eq!(
        props["defaults"]["button"]["look"],
        json!({ "shared": ["loud"] })
    );
    assert_eq!(props["may"]["starters"], json!(true));
}

#[corlith_db::test]
async fn what_is_kept_is_checked_and_needs_the_permission(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let section = |value: Value| json!({ "for": "section", "name": "One", "value": value });
    let mut empty = copied("x");
    empty["parts"] = json!([]);
    let mut newer = copied("x");
    newer["version"] = json!(2);
    let mut strange = copied("x");
    strange["parts"][0]["kind"] = json!("nothing_known");
    for (sent, field) in [
        (
            section(json!({ "corlith": "look", "version": 1, "look": {} })),
            "value",
        ),
        (section(json!("words")), "value"),
        (section(empty), "value"),
        (section(newer), "value"),
        (section(strange), "value"),
        (section(copied(&"x".repeat(800 * 1024))), "value"),
        (
            json!({ "for": "section", "name": " ", "value": copied("x") }),
            "name",
        ),
        (
            json!({ "for": "section", "name": "One", "category": "x".repeat(81), "value": copied("x") }),
            "category",
        ),
    ] {
        let answer = root.post_json(STARTERS, &sent).await;
        assert_eq!(
            answer.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{field}: {}",
            answer.text()
        );
        assert!(
            answer.text().contains(&format!("\"{field}\"")),
            "{}",
            answer.text()
        );
    }
    assert!(starters_of(&mut root).await.is_empty());

    // Who designs may put them in; keeping them for others is a right of its own.
    role(ctx, "designer", &["admin.access", "design.use"]).await;
    user(ctx, "designer", &["designer"]).await;
    let mut designer = login(&app, "designer").await;
    let kept = root
        .post_json(STARTERS, &section(copied("Bread")))
        .await
        .json();
    let id = kept["id"].as_str().expect("id");
    assert_eq!(starters_of(&mut designer).await.len(), 1);
    for (path, body) in [
        (STARTERS.to_owned(), section(copied("Mine"))),
        (format!("{STARTERS}/{id}"), json!({ "name": "Mine" })),
        (format!("{STARTERS}/{id}/delete"), json!({})),
    ] {
        let answer = designer.post_json(&path, &body).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{path}");
    }
    role(ctx, "words", &["admin.access"]).await;
    user(ctx, "words", &["words"]).await;
    let mut words = login(&app, "words").await;
    assert_eq!(words.get(STARTERS).await.status, StatusCode::FORBIDDEN);
    assert_eq!(starters_of(&mut root).await, vec![kept]);
}

/// Proof for the check of files: without it a designer could have a private file described to
/// everybody who puts the section in.
#[corlith_db::test]
async fn a_kept_section_names_no_file_its_author_may_not_see(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let file = uploaded(&mut root, "plans").await;
    role(
        ctx,
        "keeper",
        &["admin.access", "design.use", "design.starters"],
    )
    .await;
    user(ctx, "keeper", &["keeper"]).await;
    let mut keeper = login(&app, "keeper").await;
    let mut value = copied("x");
    value["parts"] = json!([{ "kind": "file", "id": "p", "file": file }]);
    let sent = json!({ "for": "section", "name": "One", "value": value });
    let refused = keeper.post_json(STARTERS, &sent).await;
    assert_eq!(
        refused.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        refused.text()
    );
    let taken = root.post_json(STARTERS, &sent).await;
    assert_eq!(taken.status, StatusCode::OK, "{}", taken.text());
    let id = taken.json()["id"].as_str().expect("id").to_owned();
    let path = format!("{STARTERS}/{id}");
    // Whoever puts it in is told of the file only when they may see it.
    assert_eq!(
        root.get(&path).await.json()["files"][&file]["filename"],
        "plans.txt"
    );
    assert_eq!(keeper.get(&path).await.json()["files"], json!({}));
}

#[corlith_db::test]
async fn the_survey_counts_parts_and_finds_what_is_missing(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let item = landing(ctx, designed("One")).await;
    let file = uuid::Uuid::now_v7();
    let mut broken = designed("Two");
    broken["parts"].as_array_mut().expect("parts").extend([
        json!({ "kind": "file", "id": "f", "file": file }),
        json!({ "kind": "piece", "id": "k", "plugin": "events", "name": "calendar" }),
    ]);
    // As a restore of older data would have it: no save would take it.
    let other = landing(ctx, designed("Two")).await;
    let mut fields = latest(ctx, &other).await.fields;
    fields.insert("body".to_owned(), broken);
    let written = Query::update()
        .table("entities")
        .value("fields", Expr::value(Value::Object(fields)))
        .and_where(Expr::col("id").eq(other.id))
        .to_owned();
    ctx.db.execute(&written).await.expect("written");

    let survey = root.get("/admin/design/survey").await;
    assert_eq!(survey.status, StatusCode::OK, "{}", survey.text());
    let survey = survey.json();
    assert_eq!(survey["pages"], json!(2));
    assert_eq!(survey["kinds"]["paragraph"]["pages"], json!(2));
    assert_eq!(survey["kinds"]["events/calendar"]["parts"], json!(1));
    let places = survey["kinds"]["box"]["places"].as_array().expect("places");
    assert!(places.iter().any(|place| place["id"] == json!(item.id)));
    assert_eq!(survey["broken"], json!(1));
    assert_eq!(survey["problems"][0]["place"]["id"], json!(other.id));
    assert_eq!(
        survey["problems"][0]["wrong"],
        json!(["file_missing", "piece_missing"])
    );

    let mut words = editor(&app, "words").await;
    let refused = words.get("/admin/design/survey").await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
}

#[corlith_db::test]
async fn a_part_taken_off_the_list_is_not_offered(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let item = landing(ctx, designed("One")).await;
    let before = opened(&mut root, &item).await["site_styles"].clone();
    let offers = |props: &Value| -> Vec<String> {
        let parts = props["offered"].as_array().expect("list").iter();
        parts
            .filter_map(|part| Some(part["kind"].as_str()?.to_owned()))
            .collect()
    };
    for (off, status) in [
        (json!(["Not a kind"]), StatusCode::UNPROCESSABLE_ENTITY),
        (json!(["map", "events/calendar"]), StatusCode::OK),
    ] {
        let mut value = before.clone();
        value["parts_off"] = off;
        let saved = root
            .post_json(
                "/admin/design/site-styles",
                &json!({ "value": value, "before": before }),
            )
            .await;
        assert_eq!(saved.status, status, "{}", saved.text());
    }
    let props = opened(&mut root, &item).await;
    let offered = offers(&props);
    assert!(!offered.contains(&"map".to_owned()) && offered.contains(&"box".to_owned()));
}

#[corlith_db::test]
async fn preferences_belong_to_the_account(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    admin(ctx).await;
    let item = landing(ctx, designed("One")).await;
    let mut root = login(&app, "root").await;
    let mut words = editor(&app, "words").await;
    let kept = json!({ "prefs": { "scheme": "dark" } });
    let saved = root.post_json("/admin/design/prefs", &kept).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    assert_eq!(opened(&mut root, &item).await["prefs"], kept["prefs"]);
    assert_eq!(opened(&mut words, &item).await["prefs"], json!({}));
    let large = json!({ "prefs": { "scheme": "x".repeat(40 * 1024) } });
    let refused = root.post_json("/admin/design/prefs", &large).await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    root.post_json("/admin/design/prefs", &json!({ "prefs": {} }))
        .await;
    assert_eq!(opened(&mut root, &item).await["prefs"], json!({}));
}

#[corlith_db::test]
async fn a_new_item_can_go_straight_to_its_design(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let new = "/admin/content/content/new/landing";
    let mut create = async |field: &str| {
        let sent = json!({ "title": "Bakery", "fields": {}, "design": field });
        let answer = send(&mut root, Method::POST, new, sent, new).await;
        answer.headers["location"]
            .to_str()
            .expect("text")
            .to_owned()
    };
    let location = create("body").await;
    assert!(
        location.starts_with("/admin/content/content/") && location.ends_with("/design?field=body"),
        "{location}"
    );
    // A field without a design leads nowhere new.
    assert_eq!(create("plain").await, "/admin/content/content");
}

/// Proof for the two windows of one account: a window that has not seen the last draft may not
/// put its own in the place of it, whichever of the two editors it is, nor throw it away.
#[corlith_db::test]
async fn a_window_never_writes_over_the_draft_of_another(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    let item = landing(ctx, designed("One")).await;
    let base = format!("/admin/content/content/{}", item.id);
    let drafts = format!("{}/working-copy", address(&item));
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let with = |body: Value, last: &Value| {
        let mut body = body;
        body["saved_at"] = last.clone();
        body
    };
    // Both windows are opened, and one saves.
    let first = opened(&mut root, &item).await["draft_saved_at"].clone();
    assert_eq!(first, Value::Null);
    let theirs = root
        .post_json(&drafts, &with(sent(&item, designed("Window one")), &first))
        .await;
    assert_eq!(theirs.status, StatusCode::OK, "{}", theirs.text());
    let form = |last: &Value| {
        with(
            json!({ "title": "Other", "published": true, "fields": { "body": designed("One") }, "revision_id": item.latest_revision_id() }),
            last,
        )
    };
    let untold = {
        let mut old = sent(&item, designed("An older interface"));
        old["keep"] = json!(true);
        old
    };
    for (path, body) in [
        (
            drafts.clone(),
            with(sent(&item, designed("Window two")), &first),
        ),
        // What says the same as the page would only have thrown the draft away.
        (drafts.clone(), with(sent(&item, designed("One")), &first)),
        (drafts.clone(), untold),
        (format!("{base}/working-copy"), form(&first)),
        (
            format!("{drafts}/discard"),
            with(json!({ "field": "body" }), &first),
        ),
        (
            format!("{base}/working-copy/discard"),
            with(json!({}), &first),
        ),
    ] {
        let answer = root.post_json(&path, &body).await;
        assert_eq!(
            answer.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{path} {body}"
        );
        assert!(
            answer.json()["error"]["fields"]["saved_at"].is_array(),
            "{}",
            answer.text()
        );
        let now = opened(&mut root, &item).await;
        assert_eq!(now["working_copy"]["value"], designed("Window one"));
    }
    // An answer that was lost: the same again is taken, and says when it was saved.
    let again = root
        .post_json(&drafts, &with(sent(&item, designed("Window one")), &first))
        .await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.text());
    assert_eq!(again.json()["saved_at"], theirs.json()["saved_at"]);
    // Whoever has seen it goes on, in either editor.
    let now = opened(&mut root, &item).await["draft_saved_at"].clone();
    assert_eq!(now, theirs.json()["saved_at"]);
    let other = root
        .post_json(&format!("{base}/working-copy"), &form(&now))
        .await;
    assert_eq!(other.status, StatusCode::OK, "{}", other.text());
    let edit = root.inertia_get(&format!("{base}/edit")).await.page().props;
    assert_eq!(edit["draft_saved_at"], other.json()["saved_at"]);
    // Published from a window that has not seen it: the page is saved, the draft stays.
    let answer = root
        .post_json(
            &address(&item),
            &with(published(&item, designed("Two")), &now),
        )
        .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    let edit = root.inertia_get(&format!("{base}/edit")).await.page().props;
    assert_eq!(edit["working_copy"]["draft"]["title"], "Other");
    assert_eq!(edit["draft_saved_at"], other.json()["saved_at"]);
}

/// Proof for the content form: saving the item threw the account's draft away also when another
/// window had saved it since the form was opened. And a window that is told so can fetch the other
/// draft, with the time that lets it go on.
#[corlith_db::test]
async fn saving_the_item_leaves_the_draft_of_another_window(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    let item = landing(ctx, designed("One")).await;
    let base = format!("/admin/content/content/{}", item.id);
    let drafts = format!("{}/working-copy", address(&item));
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let draft =
        async |root: &mut TestClient| root.get(&format!("{drafts}?field=body")).await.json();
    assert_eq!(
        draft(&mut root).await,
        json!({ "value": designed("One"), "saved_at": null })
    );
    let saved = drafted(&mut root, &item, &drafts, &sent(&item, designed("Theirs"))).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    let at = saved.json()["saved_at"].clone();
    let earlier = json!("2001-01-01T00:00:00Z");
    // A form that has seen no draft, one that is not told of drafts, one that saw an older one.
    for (n, seen) in [Some(Value::Null), None, Some(earlier), Some(at.clone())]
        .into_iter()
        .enumerate()
    {
        let mut body = json!({ "title": format!("Saved {n}"), "published": true, "fields": { "body": designed("One") }, "revision_id": latest(ctx, &item).await.latest_revision_id() });
        let done = seen.as_ref() == Some(&at);
        if let Some(seen) = seen {
            body["saved_at"] = seen;
        }
        let answer = send(&mut root, Method::PUT, &base, body, &format!("{base}/edit")).await;
        assert_eq!(answer.status.as_u16(), 303, "{}", answer.text());
        assert_eq!(latest(ctx, &item).await.title, format!("Saved {n}"));
        let left = if done {
            json!({ "value": designed("One"), "saved_at": null })
        } else {
            json!({ "value": designed("Theirs"), "saved_at": at })
        };
        assert_eq!(draft(&mut root).await, left, "{n}");
    }
    // It is the account's own, of a field that may be designed.
    user(ctx, "nobody", &[]).await;
    let mut other = login(&app, "nobody").await;
    let answer = other.get(&format!("{drafts}?field=body")).await;
    assert_ne!(answer.status, StatusCode::OK);
    let answer = root.get(&format!("{drafts}?field=title")).await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
}

/// Proof for the canvas: what live parts show costs queries, so one account may not ask for it
/// without end.
#[corlith_db::test]
async fn the_canvas_is_filled_in_only_so_often(db: Db) {
    let app = app_with(db, |builder| {
        builder.clock(corlith_cache::ManualClock::new(chrono::Utc::now()))
    })
    .await;
    let ctx = app.context();
    pages(ctx).await;
    let item = landing(ctx, designed("One")).await;
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let path = format!("{}/render", address(&item));
    let body =
        json!({ "field": "body", "parts": [{ "kind": "site", "id": "s", "shows": "name" }] });
    let mut taken = 0;
    let refused = loop {
        let answer = root.post_json(&path, &body).await;
        if answer.status != StatusCode::OK {
            break answer;
        }
        taken += 1;
        assert!(taken <= 30, "no end to it");
    };
    assert_eq!(taken, 30);
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    // The drafts of the same account are counted by themselves.
    let draft = root
        .post_json(
            &format!("{}/working-copy", address(&item)),
            &sent(&item, designed("Two")),
        )
        .await;
    assert_eq!(draft.status, StatusCode::OK, "{}", draft.text());
}

/// Proof for the ordinary check of what is kept: an item its keeper may not see is neither named
/// nor kept, and what no page could be saved with is not handed to everybody either.
#[corlith_db::test]
async fn a_kept_section_is_checked_as_a_page_is(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    admin(ctx).await;
    let secret = corlith_kernel::text::as_site(ctx.entities.create(
        NewEntity::new(
            name("content"),
            name("landing"),
            EntityData::new("Secret plans").published(false),
        ),
        RevisionMeta::default(),
    ))
    .await
    .expect("item");
    role(
        ctx,
        "keeper",
        &["admin.access", "design.use", "design.starters"],
    )
    .await;
    user(ctx, "keeper", &["keeper"]).await;
    let mut keeper = login(&app, "keeper").await;
    let section = |part: Value, look: Value| {
        let mut value = copied("x");
        value["parts"] = json!([part]);
        value["design"] = look;
        json!({ "for": "section", "name": "One", "value": value })
    };
    let embed = section(
        json!({ "kind": "embed", "id": "p", "entity_type": "content", "item": secret.id }),
        json!({}),
    );
    let words = json!({ "kind": "paragraph", "id": "p", "text": [{ "text": "x" }] });
    for sent in [
        embed.clone(),
        section(
            json!({ "kind": "paragraph", "id": "p", "text": [{ "text": "x", "link": "javascript:alert(1)" }] }),
            json!({}),
        ),
        section(
            json!({ "kind": "piece", "id": "p", "plugin": "nobody", "name": "nothing", "settings": {} }),
            json!({}),
        ),
        // Over the page, without the permission.
        section(
            json!({ "kind": "box", "id": "p", "parts": [] }),
            json!({ "p": { "styles": { "self": { "base": { "position": "fixed" } } } } }),
        ),
        json!({ "for": "default", "name": "button", "value": { "corlith": "look", "version": 1, "site": "x", "look": { "styles": { "self": { "base": { "padding": "wrong" } } } } } }),
    ] {
        let answer = keeper.post_json(STARTERS, &sent).await;
        assert_eq!(
            answer.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{sent}: {}",
            answer.text()
        );
        assert!(answer.text().contains("\"value\""), "{}", answer.text());
        assert!(!answer.text().contains("Secret"), "{}", answer.text());
    }
    let taken = keeper.post_json(STARTERS, &section(words, json!({}))).await;
    assert_eq!(taken.status, StatusCode::OK, "{}", taken.text());
    let mut root = login(&app, "root").await;
    let taken = root.post_json(STARTERS, &embed).await;
    assert_eq!(taken.status, StatusCode::OK, "{}", taken.text());
}

async fn picture(client: &mut TestClient) -> String {
    let body = [
        b"--b\r\nContent-Disposition: form-data; name=\"file\"; filename=\"loaf.jpg\"\r\n\
          Content-Type: image/jpeg\r\n\r\n",
        common_picture::PHONE,
        b"\r\n--b--\r\n",
    ]
    .concat();
    let request = corlith_http::testing::request(Method::POST, "/admin/media")
        .header("content-type", "multipart/form-data; boundary=b")
        .header("accept", "application/json")
        .body(axum::body::Body::from(body))
        .expect("request");
    let answer = client.send(request).await;
    assert!(answer.status.is_success(), "{}", answer.text());
    answer.json()["file"]["id"].as_str().expect("id").to_owned()
}

/// A description of a picture that is being written holds up nothing else: the draft is saved and
/// comes back as it was left. The item is not saved without one, in the designer or the form.
#[corlith_db::test]
async fn a_picture_without_a_description_is_kept_as_a_draft_and_not_published(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pages(ctx).await;
    let item = landing(ctx, designed("One")).await;
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let file = picture(&mut root).await;
    let page = |words: &str, alt: &str| {
        let mut page = designed(words);
        page["parts"][0]["parts"]
            .as_array_mut()
            .expect("parts")
            .extend([
                json!({ "kind": "image", "id": "i", "file": file, "alt": alt }),
                json!({ "kind": "gallery", "id": "g", "items": [{ "id": "g1", "file": file, "alt": alt }] }),
                json!({ "kind": "compare", "id": "c",
                    "before": { "file": file, "alt": alt, "label": "Then" },
                    "after": { "file": file, "alt": alt, "label": "Now" } }),
            ]);
        page
    };
    let drafts = format!("{}/working-copy", address(&item));
    for alt in ["", "  "] {
        let left = page("Changed too", alt);
        let answer = drafted(&mut root, &item, &drafts, &sent(&item, left.clone())).await;
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
        assert_eq!(
            opened(&mut root, &item).await["working_copy"]["value"],
            left
        );

        let refused = drafted(&mut root, &item, &address(&item), &published(&item, left)).await;
        assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(refused.text().contains("what the picture shows"));
    }
    let stored = latest(ctx, &item).await;
    assert_eq!(
        stored.fields["body"],
        designed("One"),
        "nothing is published"
    );

    // Whatever else is wrong with a picture is refused in a draft as before.
    let mut wrong = page("Three", "");
    wrong["parts"][0]["parts"][1]["link"] = json!({ "web": "javascript:alert(1)" });
    let answer = drafted(&mut root, &item, &drafts, &sent(&item, wrong)).await;
    assert_eq!(answer.status, StatusCode::UNPROCESSABLE_ENTITY);
    let long = page("Three", &"a".repeat(600));
    let answer = drafted(&mut root, &item, &drafts, &sent(&item, long)).await;
    assert_eq!(answer.status, StatusCode::UNPROCESSABLE_ENTITY);

    let whole = page("Four", "A loaf");
    let answer = drafted(
        &mut root,
        &item,
        &address(&item),
        &published(&item, whole.clone()),
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    assert_eq!(latest(ctx, &item).await.fields["body"], whole);
}
