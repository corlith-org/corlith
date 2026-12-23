//! The fifty-second security review: what the site shows a signed-in account, in the browser's
//! history.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use serde_json::json;

/// AS3: what the site shows a signed-in account is kept encrypted in the browser's history, like
/// the administration: the preview of unsaved work, an unpublished item, a list with something in
/// it, an error page with a piece only its role sees; and, since the fifty-fifth review (AV2), a
/// front page that lists nothing. What a visitor is shown is not, and nothing is where the browser
/// has no encryption to offer, since the client could not show the page.
#[corlith_db::test]
async fn what_an_account_is_shown_is_encrypted_in_history(db: Db) {
    let base = |url: &'static str| {
        let db = db.clone();
        async move {
            app_with(db, |builder| {
                builder.settings(|settings| settings.app.base_url = url.to_owned())
            })
            .await
        }
    };
    let app = base("https://site.example").await;
    let ctx = app.context();
    admin(ctx).await;
    let draft = article(ctx, "Not out yet", false, None).await;
    let mut root = login(&app, "root").await;
    // A front page that lists nothing still says who is signed in.
    assert!(root.inertia_get("/").await.page().encrypt_history);
    let public = article(ctx, "Out", true, None).await;

    let copy = root
        .post_json(
            &format!("/admin/content/content/{}/working-copy", draft.id),
            &json!({
                "title": "Unsaved", "published": false, "fields": { "body": "Unsaved" },
                "revision_id": draft.revision_id, "entry_form": "default",
            }),
        )
        .await;
    assert_eq!(copy.status, StatusCode::OK, "{}", copy.text());
    let placed = send(
        &mut root,
        Method::PUT,
        "/admin/placements",
        json!({ "placements": [{
            "id": "staff", "zone": "footer", "title": "",
            "piece": { "kind": "text", "text": "Staff notice" },
            "conditions": { "page_kinds": ["error"], "roles": ["administrator"] },
        }] }),
        "/admin/placements",
    )
    .await;
    assert_redirect(&placed, 303, "/admin/placements");

    let preview = format!("/admin/content/content/{}/preview", draft.id);
    let unpublished = format!("/content/{}", draft.id);
    let published = format!("/content/{}", public.id);
    let private = [
        (preview.as_str(), "Site/Preview"),
        (&unpublished, "Site/Entity"),
        (&published, "Site/Entity"),
        ("/", "Site/Home"),
        ("/no-such-page", "Error"),
    ];
    for (path, component) in private {
        let page = root.inertia_get(path).await.page();
        assert_eq!(page.component, component, "{path}");
        assert!(page.encrypt_history, "{path}");
    }
    let mut anyone = visitor(&app).await;
    for path in [published.as_str(), "/", "/no-such-page", "/login"] {
        let page = anyone.inertia_get(path).await.page();
        assert!(!page.encrypt_history, "{path}, to a visitor");
    }

    let app = base("http://site.example").await;
    let mut root = login(&app, "root").await;
    for (path, component) in private {
        let page = root.inertia_get(path).await.page();
        assert_eq!(page.component, component, "{path}");
        assert!(!page.encrypt_history, "{path}, where nothing can be");
    }
}
