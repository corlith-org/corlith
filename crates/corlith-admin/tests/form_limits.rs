//! What a form may send. The body is read before the handler asks for permission, so every form
//! holds 64 KiB at most (`corlith_kernel::Input`), but those listed here, which take a signed-in
//! account's 2 MiB (`LargeInput`). A new route is held to it by the source test: it takes an
//! `Input`, or stands in one of the lists.

mod common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::body::{Body, Bytes};
use axum::http::Method;
use common::*;
use corlith_db::Db;
use corlith_http::testing::{TestClient, TestResponse, inertia};
use serde_json::{Value, json};

/// The handlers of forms that may send 2 MiB, by source file, and why.
const LARGE: [(&str, &[&str]); 17] = [
    // Content: whole texts.
    (
        "cards",
        &["save", "save_translation", "own_save", "person_save"],
    ),
    ("content", &["create", "update"]),
    ("editor", &["save", "save_item", "save_new"]),
    ("plugin_parts", &["panel"]), // is sent the content form as it stands
    ("text_formats", &["save", "preview"]),
    ("translations", &["create"]),
    // Designs.
    (
        "design",
        &["save_draft", "publish", "render", "save_site_styles"],
    ),
    ("design_starters", &["keep"]),
    // Lists and trees sent as a whole.
    ("config_translation", &["save"]),
    ("display", &["save_presentation", "save_entry_form"]),
    ("listings", &["create", "update", "preview"]),
    ("menus", &["save"]),
    ("people", &["save_permissions"]),
    ("placements", &["save"]),
    ("plugins", &["save_settings"]),
    ("structure", &["create", "update"]),
    ("terms", &["save_tree"]),
];

/// Every other place of the site's code that reads a request's body itself, each with a bound of
/// its own: the uploads (after the permission, `media.max_upload_bytes` and the like), the web
/// API, packages' pages and the setup page.
const READERS: [&str; 9] = [
    "corlith-admin/src/config.rs",
    "corlith-admin/src/media.rs",
    "corlith-admin/src/plugins.rs",
    "corlith-cli/src/setup/web.rs",
    "corlith-kernel/src/api/handlers.rs",
    "corlith-kernel/src/body_limit.rs",
    "corlith-kernel/src/extract.rs",
    "corlith-kernel/src/plugin_public/bodies.rs",
    "corlith-kernel/src/plugin_public/forms.rs",
];

/// The render service that tests run in its stead is no route of the site.
const OF_TESTS: &str = "corlith-kernel/src/ssr.rs: render";

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .to_path_buf()
}

/// The sources below `folder`, without their unit tests: `(path from crates/, text)`.
fn sources(folder: &Path, found: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(folder).expect("a folder") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let text = std::fs::read_to_string(&path).expect("a source");
            let text = text.replace("\r\n", "\n");
            let code = text.split("\n#[cfg(test)]\nmod ").next().unwrap_or("");
            let name = path.strip_prefix(crates()).expect("below crates/");
            let name = name.to_string_lossy().replace('\\', "/");
            found.push((name, code.to_owned()));
        }
    }
}

/// `(name, parameters)` of every async function in `code`.
fn functions(code: &str) -> Vec<(&str, &str)> {
    let starts = code.split("async fn ").skip(1);
    let parsed = starts.filter_map(|rest| {
        let name = rest.split(['(', '<']).next()?;
        let parameters = rest.split("\n}").next()?.split(") ->").next()?;
        Some((name, parameters))
    });
    parsed.collect()
}

#[test]
fn every_form_is_held_to_a_limit() {
    let mut code = Vec::new();
    for krate in ["corlith-admin", "corlith-kernel", "corlith-cli"] {
        sources(&crates().join(krate).join("src"), &mut code);
    }
    let mut large = BTreeSet::new();
    let mut readers = BTreeSet::new();
    let mut by_axum = Vec::new();
    for (path, code) in &code {
        for (name, parameters) in functions(code) {
            if parameters.contains(": LargeInput") {
                large.insert(format!("{path}: {name}"));
            }
            // Extractors of axum that read up to the route's 2 MiB for anybody.
            for reader in [
                ": Json<",
                ": Form<",
                ": Bytes,",
                "Json(",
                "Form(",
                ": Multipart",
            ] {
                let route = format!("{path}: {name}");
                let read = parameters.contains(reader) && parameters.contains("State<");
                if read && route != OF_TESTS {
                    by_axum.push(route);
                }
            }
        }
        let reads = [
            "Multipart::from_request(",
            "Form::<",
            "Json::<",
            "Bytes::from_request(",
            "body::to_bytes(body",
            "into_limited_body(",
            "body.frame()",
            "incoming.frame()",
        ];
        if reads.iter().any(|read| code.contains(read)) {
            readers.insert(path.as_str());
        }
    }
    assert_eq!(by_axum, [""; 0], "take an `Input`");
    let listed: BTreeSet<String> = LARGE
        .iter()
        .flat_map(|(file, names)| {
            let named = move |name| format!("corlith-admin/src/{file}.rs: {name}");
            names.iter().map(named)
        })
        .collect();
    assert_eq!(
        large, listed,
        "a form of 2 MiB is listed here, with its reason"
    );
    assert_eq!(
        readers,
        BTreeSet::from(READERS),
        "read bodies through `Input`"
    );
}

/// A body of `bytes` in parts of 1 KiB, and how many of them were asked for.
fn counted(bytes: usize) -> (Body, Arc<AtomicUsize>) {
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    let parts = (0..bytes / 1024).map(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        Ok::<_, std::io::Error>(Bytes::from(vec![b' '; 1024]))
    });
    (Body::from_stream(futures::stream::iter(parts)), asked)
}

/// The errors of the form a refused submission comes back to.
async fn answered(client: &mut TestClient, response: &TestResponse) -> Value {
    client.follow(response, true).await.page().props["errors"].clone()
}

#[corlith_db::test]
async fn a_form_past_its_limit_is_answered_on_the_form(db: Db) {
    let app = app(db).await;
    admin(app.context()).await;
    let mut anyone = visitor(&app).await;
    let long = json!({ "username": "x".repeat(70 * 1024), "password": "y" });
    let response = anyone.inertia_json(Method::POST, "/login", &long).await;
    let errors = answered(&mut anyone, &response).await;
    let said = errors["form"].to_string();
    assert!(
        said.contains("64 KB") && said.contains("Nothing was saved"),
        "{said}"
    );

    // A large form of an account goes through to its handler; past 2 MiB it is answered alike.
    let mut root = login(&app, "root").await;
    let text = |bytes: usize| json!({ "name": "x".repeat(bytes) });
    let path = "/admin/structure/content";
    let response = root
        .inertia_json(Method::POST, path, &text(500 * 1024))
        .await;
    let errors = answered(&mut root, &response).await;
    assert!(
        !errors.to_string().contains("Nothing was saved"),
        "{errors}"
    );
    let (body, _) = counted(3 * 1024 * 1024);
    let request = inertia(Method::POST, path, root.version())
        .header("content-type", "application/json")
        .body(body)
        .expect("a request");
    let response = root.send(request).await;
    let errors = answered(&mut root, &response).await;
    assert!(errors["form"].to_string().contains("2 MB"), "{errors}");
}

/// Of a large form nobody signed in for, nothing is read.
#[corlith_db::test]
async fn a_large_form_is_not_read_for_a_visitor(db: Db) {
    let app = app(db).await;
    let mut anyone = visitor(&app).await;
    let (body, asked) = counted(1024 * 1024);
    let request = inertia(Method::POST, "/admin/structure/content", anyone.version())
        .header("content-type", "application/json")
        .body(body)
        .expect("a request");
    let response = anyone.send(request).await;
    assert_redirect(&response, 302, "/login");
    assert_eq!(asked.load(Ordering::SeqCst), 0);
}
