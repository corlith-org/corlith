//! The fifty-fifth security review: which pages the browser keeps encrypted in its history.

mod common;

use axum::body::Body;
use common::*;
use corlith_db::Db;
use corlith_http::headers::{X_INERTIA_PARTIAL_COMPONENT, X_INERTIA_PARTIAL_DATA};
use corlith_http::inertia::Page;
use corlith_http::testing::{TestClient, inertia_get};

async fn site_at(db: &Db, url: &'static str) -> corlith_kernel::App {
    app_with(db.clone(), |builder| {
        builder.settings(|settings| settings.app.base_url = url.to_owned())
    })
    .await
}

/// Pages that list nothing private, each with its component.
const PLAIN: [(&str, &str); 5] = [
    ("/", "Site/Home"),
    ("/no-such-page", "Error"),
    ("/content/00000000-0000-4000-8000-000000000001", "Error"),
    ("/admin/no-such-page", "Error"),
    ("/login", "Auth/Login"),
];

/// AV2: every page rendered for a signed-in account holds its name, its e-mail address and its
/// menu, whatever else it shows, and so is encrypted; the same page shown to a visitor is not, nor
/// is any where the browser has no encryption to offer.
#[corlith_db::test]
async fn every_page_shown_to_an_account_is_encrypted_in_history(db: Db) {
    let app = site_at(&db, "https://site.example").await;
    admin(app.context()).await;
    let mut root = login(&app, "root").await;
    for (path, component) in PLAIN {
        let page = root.inertia_get(path).await.page();
        assert_eq!(page.component, component, "{path}");
        assert_eq!(page.props["auth"]["user"]["username"], "root", "{path}");
        assert!(page.encrypt_history, "{path}");
    }
    let mut anyone = visitor(&app).await;
    for (path, component) in PLAIN {
        if path.starts_with("/admin") {
            continue; // sent to sign in
        }
        let page = anyone.inertia_get(path).await.page();
        assert_eq!(page.component, component, "{path}");
        assert!(!page.encrypt_history, "{path}, to a visitor");
    }

    let app = site_at(&db, "http://site.example").await;
    let mut root = login(&app, "root").await;
    for (path, _) in PLAIN {
        let page = root.inertia_get(path).await.page();
        assert!(!page.encrypt_history, "{path}, where nothing can be");
    }
}

/// AV3: the client writes a partial answer to its history together with the props it kept, under
/// the answer's own flag.
#[corlith_db::test]
async fn a_partial_answer_is_encrypted_like_the_page(db: Db) {
    let app = site_at(&db, "https://site.example").await;
    admin(app.context()).await;
    let mut root = login(&app, "root").await;
    for (path, component) in PLAIN {
        let part = partial(&mut root, path, component).await;
        assert!(!part.props.contains_key("theme"), "{path}: only a part");
        assert!(part.encrypt_history, "{path}");
    }
    let part = partial(&mut visitor(&app).await, "/no-such-page", "Error").await;
    assert!(!part.encrypt_history, "to a visitor");
}

/// A partial reload of `path` that asks for one shared prop alone.
async fn partial(client: &mut TestClient, path: &str, component: &str) -> Page {
    let version = client.inertia_get(path).await.page().version;
    let request = inertia_get(path, Some(&version))
        .header(X_INERTIA_PARTIAL_COMPONENT, component)
        .header(X_INERTIA_PARTIAL_DATA, "site")
        .body(Body::empty())
        .expect("a request");
    let page = client.send(request).await.page();
    assert_eq!(page.component, component, "{path}");
    page
}

/// AV2: asking who is signed in costs a visitor no statement: on plain http, where it is not
/// asked, the same page takes as many.
#[corlith_db::test]
async fn a_visitors_page_costs_no_statement_more(db: Db) {
    let mut costs = Vec::new();
    for url in ["http://site.example", "https://site.example"] {
        let app = site_at(&db, url).await;
        let mut anyone = visitor(&app).await;
        for path in ["/", "/no-such-page"] {
            // What the application remembers is read first.
            anyone.inertia_get(path).await;
            let (page, statements) =
                corlith_db::testing::count(async { anyone.inertia_get(path).await.page() }).await;
            assert!(!page.encrypt_history, "{url}{path}");
            costs.push((path, statements));
        }
    }
    let (plain, secure) = costs.split_at(2);
    assert_eq!(plain, secure);
}
