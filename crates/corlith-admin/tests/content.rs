//! `Admin/Content/*`: listing, forms, create/update/delete, revisions, revert,
//! optimistic concurrency, own-vs-any permissions and the `entity.access` hook.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_admin::stale_revision;
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_http::testing::assert_inertia_component;
use corlith_kernel::{AppContext, HOOK_ENTITY_ACCESS};
use serde_json::{Value, json};

const EDITOR_PERMS: &[&str] = &[
    "admin.access",
    "content.article.create",
    "content.article.edit_own",
    "content.article.delete_own",
];

async fn editors(ctx: &AppContext) {
    role(ctx, "editor", EDITOR_PERMS).await;
    user(ctx, "edd", &["editor"]).await;
    user(ctx, "eve", &["editor"]).await;
}

#[corlith_db::test]
async fn index_lists_filters_and_paginates(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    article(ctx, "Alpha news", true, Some(&root)).await;
    article(ctx, "Beta draft", false, None).await;
    let mut client = login(&app, "root").await;

    let page = page(&mut client, "/admin/content/content", "Admin/Content/Index").await;
    assert_props(
        &page,
        &[
            "entity_type",
            "subtypes",
            "items",
            "filters",
            "stages",
            "columns",
            "actions",
        ],
    );
    assert_eq!(page.props["entity_type"], json!("content"));
    assert_eq!(
        page.props["filters"],
        json!({ "subtype": "", "status": "", "stage": "", "q": "", "text": "" })
    );
    let subtypes = page.props["subtypes"].as_array().expect("subtypes");
    assert_eq!(subtypes.len(), 3);
    assert_keys(&subtypes[0], &SUBTYPE_KEYS);
    assert_keys(&subtypes[0]["fields"][0], &FIELD_KEYS);
    assert_keys(&page.props["items"], &PAGINATED_KEYS);
    assert_eq!(page.props["items"]["total"], json!(2));
    let first = &page.props["items"]["items"][0];
    assert_keys(first, &SUMMARY_KEYS);

    let titles = |page: &corlith_http::inertia::Page| -> Vec<String> {
        page.props["items"]["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|item| item["title"].as_str().expect("title").to_owned())
            .collect()
    };
    let filtered = page_of(
        &mut client,
        "/admin/content/content?status=published&subtype=article&q=alpha",
    )
    .await;
    assert_eq!(titles(&filtered), ["Alpha news"]);
    assert_eq!(
        filtered.props["filters"],
        json!({ "subtype": "article", "status": "published", "stage": "", "q": "alpha", "text": "" })
    );
    assert_eq!(filtered.props["items"]["items"][0]["owner"], json!("root"));
    let drafts = page_of(&mut client, "/admin/content/content?status=unpublished").await;
    assert_eq!(titles(&drafts), ["Beta draft"]);
    assert_eq!(drafts.props["items"]["items"][0]["owner"], Value::Null);
    let unknown = page_of(
        &mut client,
        "/admin/content/content?status=weird&subtype=nope&offset=abc",
    )
    .await;
    assert_eq!(
        unknown.props["filters"],
        json!({ "subtype": "", "status": "", "stage": "", "q": "", "text": "" })
    );
    let offset = page_of(&mut client, "/admin/content/content?offset=1").await;
    assert_eq!(offset.props["items"]["offset"], json!(1));
    assert_eq!(titles(&offset).len(), 1);
}

async fn page_of(
    client: &mut corlith_http::testing::TestClient,
    path: &str,
) -> corlith_http::inertia::Page {
    page(client, path, "Admin/Content/Index").await
}

#[corlith_db::test]
async fn create_form_create_and_validation(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    editors(ctx).await;
    let mut client = login(&app, "edd").await;

    let form = page(
        &mut client,
        "/admin/content/content/new/article",
        "Admin/Content/Form",
    )
    .await;
    assert_props(
        &form,
        &[
            "stages",
            "subtype",
            "entity",
            "entry_form",
            "terms",
            "panels",
            "text_formats",
            "media",
            "upload",
            "path",
            "meta",
            "menus",
            "menu_link",
            "working_copy",
            "draft_saved_at",
            "item_key",
            "translation",
            "composition",
        ],
    );
    assert_eq!(form.props["entity"], Value::Null);
    assert_keys(&form.props["subtype"], &SUBTYPE_KEYS);
    assert_eq!(form.props["subtype"]["fields"][0]["settings"], json!({}));
    assert_eq!(form.props["subtype"]["fields"][0]["cardinality"], json!(1));

    let referer = "/admin/content/content/new/article";
    let response = send(
        &mut client,
        Method::POST,
        referer,
        json!({ "title": "  ", "published": true, "fields": { "body": null, "bogus": 1 } }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(
        errors,
        json!({ "title": "is required", "fields.bogus": "is not a field of this subtype" })
    );

    let response = send(
        &mut client,
        Method::POST,
        referer,
        json!({ "title": "Hello", "published": true, "fields": { "body": "Text" } }),
        referer,
    )
    .await;
    assert_redirect(&response, 302, "/admin/content/content");
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Created \u{201c}Hello\u{201d}."]
    );
    let page = page(&mut client, "/admin/content/content", "Admin/Content/Index").await;
    assert_eq!(page.props["items"]["items"][0]["owner"], json!("edd"));

    // No create permission for pages.
    let response = client.inertia_get("/admin/content/content/new/page").await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    let response = send(
        &mut client,
        Method::POST,
        "/admin/content/content/new/page",
        json!({ "title": "x" }),
        "/",
    )
    .await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    // Unknown subtype and entity type.
    assert_eq!(
        client
            .inertia_get("/admin/content/content/new/nope")
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client
            .inertia_get("/admin/content/nope/new/article")
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[corlith_db::test]
async fn multi_value_item_errors_are_keyed_by_index(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;
    let subtype = json!({
        "name": "event", "label": "Event", "description": "",
        "fields": [{ "name": "tags", "label": "Tags", "description": "", "field_type": "integer",
                     "required": false, "cardinality": null, "settings": {} }]
    });
    let response = send(
        &mut client,
        Method::POST,
        "/admin/structure/content",
        subtype,
        "/admin/structure/content/new",
    )
    .await;
    assert_redirect(&response, 302, "/admin/structure");
    let referer = "/admin/content/content/new/event";
    let response = send(
        &mut client,
        Method::POST,
        referer,
        json!({ "title": "E", "fields": { "tags": [1, "two", 3] } }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(errors, json!({ "fields.tags.1": "must be an integer" }));
}

#[corlith_db::test]
async fn edit_update_and_stale_revision(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let entity = article(ctx, "Original", true, Some(&root)).await;
    let mut client = login(&app, "root").await;
    let edit = format!("/admin/content/content/{}/edit", entity.id);

    let form = page(&mut client, &edit, "Admin/Content/Form").await;
    assert_props(
        &form,
        &[
            "stages",
            "subtype",
            "entity",
            "entry_form",
            "terms",
            "panels",
            "text_formats",
            "media",
            "upload",
            "path",
            "meta",
            "menus",
            "menu_link",
            "working_copy",
            "draft_saved_at",
            "item_key",
            "translation",
            "composition",
            "schedule",
            "may_share",
        ],
    );
    assert_keys(&form.props["entity"], &ENTITY_KEYS);
    assert_eq!(
        form.props["entity"]["revision_id"],
        json!(entity.revision_id)
    );
    assert_eq!(
        form.props["entity"]["fields"],
        json!({ "body": "Body text" })
    );

    let path = format!("/admin/content/content/{}", entity.id);
    let response = send(
        &mut client,
        Method::PUT,
        &path,
        json!({ "title": "Changed", "published": false, "fields": { "body": "New" }, "revision_id": entity.revision_id }),
        &edit,
    )
    .await;
    assert_redirect(&response, 303, "/admin/content/content");
    let saved = ctx.entities.get(entity.id).await.expect("exists");
    assert_eq!((saved.title.as_str(), saved.status), ("Changed", false));
    assert_eq!(saved.owner_id, Some(root.id), "owner kept");

    // The old revision id is now stale: the edit comes back as a `revision_id` error.
    let response = send(
        &mut client,
        Method::PUT,
        &path,
        json!({ "title": "Lost update", "published": true, "fields": {}, "revision_id": entity.revision_id }),
        &edit,
    )
    .await;
    let errors = errors_after(&mut client, &response, &edit).await;
    assert_eq!(errors, json!({ "revision_id": stale_revision() }));
    assert_eq!(
        ctx.entities.get(entity.id).await.expect("exists").title,
        "Changed"
    );

    for revision in [json!(null), json!("nope")] {
        let response = send(
            &mut client,
            Method::PUT,
            &path,
            json!({ "title": "x", "revision_id": revision }),
            &edit,
        )
        .await;
        let errors = errors_after(&mut client, &response, &edit).await;
        assert!(errors["revision_id"].is_string(), "{errors}");
    }
    // Wrong entity type in the path.
    let response = client
        .inertia_get(&format!("/admin/content/term/{}/edit", entity.id))
        .await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

#[corlith_db::test]
async fn revisions_and_revert(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let entity = article(ctx, "First", true, Some(&root)).await;
    let mut client = login(&app, "root").await;
    let path = format!("/admin/content/content/{}", entity.id);
    send(
        &mut client,
        Method::PUT,
        &path,
        json!({ "title": "Second", "published": true, "fields": { "body": "B" }, "revision_id": entity.revision_id }),
        "/",
    )
    .await;

    let revisions_path = format!("{path}/revisions");
    let page = page(&mut client, &revisions_path, "Admin/Content/Revisions").await;
    assert_props(&page, &["entity", "revisions"]);
    assert_keys(&page.props["entity"], &SUMMARY_KEYS);
    let revisions = page.props["revisions"]
        .as_array()
        .expect("revisions")
        .clone();
    assert_eq!(revisions.len(), 2);
    assert_keys(
        &revisions[0],
        &[
            "id",
            "title",
            "author",
            "message",
            "created_at",
            "current",
            "pending",
            "stage",
            "by",
        ],
    );
    // How it was made, as the save recorded it: the account, through the admin.
    assert_eq!(
        revisions[0]["by"],
        json!({ "kind": "account", "front": "admin", "tool": null, "token": null, "agent": null })
    );
    assert_eq!(revisions[0]["title"], json!("Second"));
    assert_eq!(revisions[0]["current"], json!(true));
    assert_eq!(revisions[0]["author"], json!("root"));
    assert_eq!(revisions[0]["message"], json!("Updated"));
    assert_eq!(revisions[1]["current"], json!(false));
    assert_eq!(revisions[1]["author"], Value::Null);

    let old = revisions[1]["id"].as_str().expect("id");
    let response = client
        .inertia_json(
            Method::POST,
            &format!("{revisions_path}/{old}/revert"),
            &json!({}),
        )
        .await;
    assert_redirect(&response, 302, &revisions_path);
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Reverted \u{201c}First\u{201d} to an earlier revision."]
    );
    assert_eq!(
        ctx.entities.get(entity.id).await.expect("exists").title,
        "First"
    );
    let response = client
        .inertia_json(
            Method::POST,
            &format!("{revisions_path}/{}/revert", uuid::Uuid::now_v7()),
            &json!({}),
        )
        .await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

#[corlith_db::test]
async fn own_versus_any_edit_and_delete(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    editors(ctx).await;
    let edd = ctx
        .users
        .find_by_username("edd")
        .await
        .expect("query")
        .expect("edd");
    let eve = ctx
        .users
        .find_by_username("eve")
        .await
        .expect("query")
        .expect("eve");
    let mine = article(ctx, "Mine", true, Some(&edd)).await;
    let theirs = article(ctx, "Theirs", true, Some(&eve)).await;
    let mut client = login(&app, "edd").await;

    page(
        &mut client,
        &format!("/admin/content/content/{}/edit", mine.id),
        "Admin/Content/Form",
    )
    .await;
    let response = client
        .inertia_get(&format!("/admin/content/content/{}/edit", theirs.id))
        .await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    assert_inertia_component(&response, "Error");
    let response = send(
        &mut client,
        Method::PUT,
        &format!("/admin/content/content/{}", theirs.id),
        json!({ "title": "Hijack", "revision_id": theirs.revision_id }),
        "/",
    )
    .await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    let response = client
        .send(
            corlith_http::testing::inertia(
                Method::DELETE,
                &format!("/admin/content/content/{}", theirs.id),
                client.version(),
            )
            .body(axum::body::Body::empty())
            .expect("request"),
        )
        .await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);

    let response = client
        .send(
            corlith_http::testing::inertia(
                Method::DELETE,
                &format!("/admin/content/content/{}", mine.id),
                client.version(),
            )
            .body(axum::body::Body::empty())
            .expect("request"),
        )
        .await;
    assert_redirect(&response, 303, "/admin/content/content");
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Deleted \u{201c}Mine\u{201d}."]
    );
    assert!(ctx.entities.get(mine.id).await.is_err());

    // `edit_any` / `delete_any` cover everyone's content.
    ctx.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "editor",
            "content.article.edit_any",
        )
        .await
        .expect("grant");
    ctx.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "editor",
            "content.article.delete_any",
        )
        .await
        .expect("grant");
    page(
        &mut client,
        &format!("/admin/content/content/{}/edit", theirs.id),
        "Admin/Content/Form",
    )
    .await;
    let response = client
        .send(
            corlith_http::testing::inertia(
                Method::DELETE,
                &format!("/admin/content/content/{}", theirs.id),
                client.version(),
            )
            .body(axum::body::Body::empty())
            .expect("request"),
        )
        .await;
    assert_redirect(&response, 303, "/admin/content/content");
}

#[corlith_db::test]
async fn unpublished_content_is_hidden_from_those_who_may_not_see_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    editors(ctx).await;
    let eve = ctx
        .users
        .find_by_username("eve")
        .await
        .expect("query")
        .expect("eve");
    let draft = article(ctx, "Secret draft", false, Some(&eve)).await;
    let public = article(ctx, "Public", true, Some(&eve)).await;

    // Anonymous: not found on the site, absent from the front page.
    let mut anonymous = visitor(&app).await;
    let response = anonymous
        .inertia_get(&format!("/content/{}", draft.id))
        .await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
    let home = page(&mut anonymous, "/", "Site/Home").await;
    assert_eq!(
        home.props["items"]["items"]
            .as_array()
            .expect("items")
            .len(),
        1
    );
    page(
        &mut anonymous,
        &format!("/content/{}", public.id),
        "Site/Entity",
    )
    .await;

    // Another editor never sees someone else's draft: not under "unpublished" (which lists
    // only unpublished items), and only the published item in the full list.
    let mut edd = login(&app, "edd").await;
    let titles_of = |page: &corlith_http::inertia::Page| -> Vec<String> {
        page.props["items"]["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|i| i["title"].as_str().expect("t").to_owned())
            .collect()
    };
    let list = page(
        &mut edd,
        "/admin/content/content?status=unpublished",
        "Admin/Content/Index",
    )
    .await;
    assert!(titles_of(&list).is_empty(), "{:?}", titles_of(&list));
    assert_eq!(list.props["items"]["total"], json!(0));
    let list = page(&mut edd, "/admin/content/content", "Admin/Content/Index").await;
    assert_eq!(titles_of(&list), ["Public"]);
    assert_eq!(
        edd.inertia_get(&format!("/content/{}", draft.id))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let mut eve_client = login(&app, "eve").await;
    page(
        &mut eve_client,
        &format!("/content/{}", draft.id),
        "Site/Entity",
    )
    .await;
}

#[corlith_db::test]
async fn entity_access_hook_can_deny_but_never_grant(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    editors(ctx).await;
    let eve = ctx
        .users
        .find_by_username("eve")
        .await
        .expect("query")
        .expect("eve");
    let edd = ctx
        .users
        .find_by_username("edd")
        .await
        .expect("query")
        .expect("edd");
    let theirs = article(ctx, "Theirs", true, Some(&eve)).await;
    let locked = article(ctx, "Locked", true, Some(&edd)).await;

    // Grants everything it sees, and denies updates of "Locked".
    ctx.hooks.register(
        HOOK_ENTITY_ACCESS,
        "test",
        0,
        handler_fn(|mut payload: Value| async move {
            let locked = payload["entity"]["title"] == json!("Locked")
                && payload["operation"] == json!("update");
            payload["allowed"] = json!(!locked);
            Ok(payload)
        }),
    );
    let mut client = login(&app, "edd").await;
    let response = client
        .inertia_get(&format!("/admin/content/content/{}/edit", theirs.id))
        .await;
    assert_eq!(
        response.status,
        StatusCode::FORBIDDEN,
        "hook cannot grant edit_any"
    );
    let response = client
        .inertia_get(&format!("/admin/content/content/{}/edit", locked.id))
        .await;
    assert_eq!(
        response.status,
        StatusCode::FORBIDDEN,
        "hook denies an owned edit"
    );
    // Viewing is untouched by the denial of updates.
    page(
        &mut client,
        &format!("/content/{}", locked.id),
        "Site/Entity",
    )
    .await;
    // A failing handler denies (fail closed): the item is not found any more.
    ctx.hooks.register(
        HOOK_ENTITY_ACCESS,
        "broken",
        1,
        handler_fn(|_| async { Err(corlith_core::Error::plugin("boom")) }),
    );
    let response = client.inertia_get(&format!("/content/{}", locked.id)).await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

/// Editors see their own drafts in the list (not other people's), and the total always
/// counts exactly what may be listed — also when an access hook hides items.
#[corlith_db::test]
async fn lists_include_own_drafts_and_counts_match(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(
        ctx,
        "writer",
        &[
            "admin.access",
            "content.view_published",
            "content.article.edit_own",
        ],
    )
    .await;
    role(
        ctx,
        "remover",
        &["admin.access", "content.article.delete_own"],
    )
    .await;
    let writer = user(ctx, "writer", &["writer"]).await;
    let remover = user(ctx, "remover", &["remover"]).await;
    let other = user(ctx, "other", &[]).await;
    article(ctx, "Mine draft", false, Some(&writer)).await;
    article(ctx, "Theirs draft", false, Some(&other)).await;
    let public = article(ctx, "Public", true, Some(&other)).await;
    article(ctx, "Removable draft", false, Some(&remover)).await;

    let titles = |page: &corlith_http::inertia::Page| -> Vec<String> {
        page.props["items"]["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|item| item["title"].as_str().expect("title").to_owned())
            .collect()
    };
    let mut client = login(&app, "writer").await;
    let list = page(&mut client, "/admin/content/content", "Admin/Content/Index").await;
    let mut seen = titles(&list);
    seen.sort();
    assert_eq!(seen, ["Mine draft", "Public"]);
    assert_eq!(list.props["items"]["total"], json!(2));
    let drafts = page(
        &mut client,
        "/admin/content/content?status=unpublished",
        "Admin/Content/Index",
    )
    .await;
    assert_eq!(titles(&drafts), ["Mine draft"]);
    assert_eq!(drafts.props["items"]["total"], json!(1));
    let second = page(
        &mut client,
        "/admin/content/content?offset=1",
        "Admin/Content/Index",
    )
    .await;
    assert_eq!(
        second.props["items"]["items"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(second.props["items"]["total"], json!(2));

    // `delete_own` alone also lists the own draft (it can be deleted from the list).
    let mut removing = login(&app, "remover").await;
    // (Every signed-in user may view published content: the default grant.)
    let list = page(
        &mut removing,
        "/admin/content/content",
        "Admin/Content/Index",
    )
    .await;
    let mut seen = titles(&list);
    seen.sort();
    assert_eq!(seen, ["Public", "Removable draft"]);
    assert_eq!(list.props["items"]["total"], json!(2));

    // Only published items, without subtype permissions: answered by the database.
    role(ctx, "reader", &["admin.access", "content.view_published"]).await;
    user(ctx, "reader", &["reader"]).await;
    let mut reading = login(&app, "reader").await;
    let list = page(
        &mut reading,
        "/admin/content/content",
        "Admin/Content/Index",
    )
    .await;
    assert_eq!(titles(&list), ["Public"]);
    let none = page(
        &mut reading,
        "/admin/content/content?status=unpublished",
        "Admin/Content/Index",
    )
    .await;
    assert_eq!(none.props["items"]["total"], json!(0));

    // A query restriction hiding an item is reflected in the total, for everyone.
    let hidden = public.id;
    ctx.hooks.register(
        "entity.restrict_query",
        "test",
        0,
        handler_fn(move |_: Value| async move {
            Ok(json!({ "restrictions": [{ "not": { "ids": [hidden] } }] }))
        }),
    );
    let list = page(&mut client, "/admin/content/content", "Admin/Content/Index").await;
    assert_eq!(titles(&list), ["Mine draft"]);
    assert_eq!(list.props["items"]["total"], json!(1));
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let list = page(&mut root, "/admin/content/content", "Admin/Content/Index").await;
    assert_eq!(list.props["items"]["total"], json!(3));
    assert_eq!(
        list.props["items"]["items"].as_array().map(Vec::len),
        Some(3)
    );
}
