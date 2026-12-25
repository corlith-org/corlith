//! Shared end-to-end fixtures: the whole app (kernel test constructor + admin module) on
//! the per-test database, users and roles, and a logged-in `TestClient`.
#![allow(dead_code)] // each test binary uses a different subset

use std::collections::BTreeSet;

use axum::http::{Method, StatusCode};
use corlith_admin::AdminModule;
use corlith_auth::{NewRole, NewUser, User};
use corlith_core::Identifier;
use corlith_db::Db;
use corlith_entity::{Entity, EntityData, NewEntity, RevisionMeta};
use corlith_http::inertia::Page;
use corlith_http::testing::{TestClient, TestResponse, assert_inertia_component};
use corlith_kernel::{App, AppBuilder, AppContext};
use serde_json::{Value, json};

pub const PASSWORD: &str = "correct horse battery staple";

pub fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

/// The app with the admin module, built through `AppBuilder::testing`.
pub async fn app(db: Db) -> App {
    app_with(db, |builder| builder).await
}

pub async fn app_with(db: Db, configure: impl FnOnce(AppBuilder) -> AppBuilder) -> App {
    configure(AppBuilder::testing(db).module(AdminModule))
        .build()
        .await
        .expect("app builds")
}

/// A role holding exactly `permissions`.
pub async fn role(ctx: &AppContext, role: &str, permissions: &[&str]) {
    ctx.roles
        .create(
            &corlith_auth::testing::authorized(),
            NewRole {
                name: role.to_owned(),
                label: role.to_owned(),
                ..NewRole::default()
            },
        )
        .await
        .expect("role created");
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            role,
            permissions.iter().copied(),
        )
        .await
        .expect("permissions set");
}

/// An active user with [`PASSWORD`] and `roles`.
pub async fn user(ctx: &AppContext, username: &str, roles: &[&str]) -> User {
    let user = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new(username, format!("{username}@example.com"), PASSWORD),
        )
        .await
        .expect("user created");
    ctx.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            user.id,
            roles.iter().copied(),
        )
        .await
        .expect("roles assigned");
    user
}

pub async fn admin(ctx: &AppContext) -> User {
    user(ctx, "root", &["administrator"]).await
}

/// A client that has visited the site once (so it holds an XSRF token).
pub async fn visitor(app: &App) -> TestClient {
    let mut client = TestClient::new(app.router());
    client.get("/login").await;
    client
}

/// A client logged in as `username`, which has confirmed it is the account (see [`sign_in`]
/// for one that has only signed in).
pub async fn login(app: &App, username: &str) -> TestClient {
    let (mut client, response) = signed_in(app, username).await;
    // Signed in (not waiting for a second step): confirm it is the account, as the admin asks
    // before privileged changes. A page is then shown, as the browser does, so its "Confirmed"
    // message is not left for the test's next page: the account's own security page, which
    // every account reaches (the redirect itself goes to `/`, which would count as a page
    // request of the site).
    if !response
        .location()
        .is_some_and(|location| location.starts_with("/login"))
    {
        let confirmed = step_up(&mut client).await;
        assert_eq!(confirmed.status, StatusCode::FOUND, "step-up of {username}");
        client.inertia_get(corlith_admin::two_step::SECURITY).await;
    }
    client
}

/// A client that has signed in as `username` and done nothing since: its next page is the
/// first one after the sign-in.
pub async fn sign_in(app: &App, username: &str) -> TestClient {
    signed_in(app, username).await.0
}

async fn signed_in(app: &App, username: &str) -> (TestClient, TestResponse) {
    let mut client = visitor(app).await;
    let response = client
        .inertia_json(
            Method::POST,
            "/login",
            &json!({ "identifier": username, "password": PASSWORD }),
        )
        .await;
    assert_eq!(
        response.status,
        StatusCode::FOUND,
        "login of {username} failed"
    );
    (client, response)
}

/// Confirm it is the signed-in account (its password again), as the admin asks before a
/// privileged change (sixteenth review G4).
pub async fn step_up(client: &mut TestClient) -> TestResponse {
    client
        .inertia_json(
            Method::POST,
            "/admin/account/step-up",
            &json!({ "password": PASSWORD }),
        )
        .await
}

/// An Inertia `GET` that must render `component` with 200.
pub async fn page(client: &mut TestClient, path: &str, component: &str) -> Page {
    let response = client.inertia_get(path).await;
    assert_eq!(
        response.status,
        StatusCode::OK,
        "GET {path}: {}",
        response.text()
    );
    let page = assert_inertia_component(&response, component);
    assert_shared_props_own(&page, component);
    page
}

/// Every page carries the shared props as their owners made them: no page prop shadows
/// `site`, `auth`, `menu` or `errors` (tenth review A17; the HTTP layer drops a page's own).
pub fn assert_shared_props_own(page: &Page, component: &str) {
    type Shape = fn(&serde_json::Value) -> bool;
    let shapes: [(&str, Shape); 5] = [
        ("site", |site| {
            // `time_zone` only where the site has chosen one.
            let mut own = keys(site);
            own.remove("time_zone");
            own == BTreeSet::from(["name".to_owned()])
        }),
        ("auth", |auth| {
            // `account` only for somebody signed in for whom packages have pages.
            let mut own = keys(auth);
            let way = auth.get("account");
            own.remove("account");
            way.is_none_or(|way| way.is_string() && !auth["user"].is_null())
                && own
                    == ["user", "roles", "permissions", "is_admin"]
                        .map(str::to_owned)
                        .into_iter()
                        .collect()
        }),
        ("menu", serde_json::Value::is_array),
        ("errors", serde_json::Value::is_object),
        ("language", |language| {
            keys(language)
                == ["code", "name", "dir", "source", "default", "enabled"]
                    .map(str::to_owned)
                    .into_iter()
                    .collect()
        }),
    ];
    for (key, shaped) in shapes {
        let value = page.props.get(key);
        assert!(
            value.is_some_and(shaped),
            "{component} overrides the shared `{key}` prop: {value:?}"
        );
    }
}

/// Send an Inertia JSON request with a same-origin `Referer` (validation failures
/// redirect back to it).
pub async fn send(
    client: &mut TestClient,
    method: Method,
    path: &str,
    body: Value,
    referer: &str,
) -> TestResponse {
    let request = corlith_http::testing::inertia(method, path, client.version())
        .header("content-type", "application/json")
        .header("referer", format!("http://localhost:8080{referer}"))
        .body(axum::body::Body::from(body.to_string()))
        .expect("request");
    client.send(request).await
}

/// Assert a redirect to `location`.
pub fn assert_redirect(response: &TestResponse, status: u16, location: &str) {
    assert_eq!(response.status.as_u16(), status, "{}", response.text());
    assert_eq!(response.location(), Some(location));
}

/// The validation errors shown after a failed submission redirected back to `referer`.
pub async fn errors_after(
    client: &mut TestClient,
    response: &TestResponse,
    referer: &str,
) -> Value {
    assert_redirect(response, 303, referer);
    let page = client.inertia_get(referer).await.page();
    page.props["errors"].clone()
}

/// The flash messages of the page after following `response`.
pub async fn flash_after(client: &mut TestClient, response: &TestResponse) -> Vec<String> {
    let page = client.follow(response, true).await.page();
    page.flash
        .and_then(|flash| flash["messages"].as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .map(|m| m["message"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The keys of a JSON object, sorted.
pub fn keys(value: &Value) -> BTreeSet<String> {
    value
        .as_object()
        .unwrap_or_else(|| panic!("not an object: {value}"))
        .keys()
        .cloned()
        .collect()
}

pub fn assert_keys(value: &Value, expected: &[&str]) {
    let expected: BTreeSet<String> = expected.iter().map(|k| (*k).to_owned()).collect();
    assert_eq!(keys(value), expected, "{value}");
}

pub const SHARED: [&str; 5] = ["site", "auth", "menu", "language", "errors"];

/// Assert the page props are exactly the shared props plus `own` (every page but the admin's
/// also carries the shared `theme` prop).
pub fn assert_props(page: &Page, own: &[&str]) {
    let mut expected: Vec<&str> = SHARED.to_vec();
    if !page.component.starts_with("Admin/") || page.component == "Site/Preview" {
        expected.push("theme");
    }
    expected.extend_from_slice(own);
    assert_keys(&Value::Object(page.props.clone()), &expected);
}

pub const SUMMARY_KEYS: [&str; 7] = [
    "id",
    "entity_type",
    "subtype",
    "title",
    "published",
    "owner",
    "updated_at",
];
pub const ENTITY_KEYS: [&str; 11] = [
    "id",
    "entity_type",
    "subtype",
    "title",
    "published",
    "owner",
    "updated_at",
    "revision_id",
    "created_at",
    "fields",
    "language",
];
pub const SUBTYPE_KEYS: [&str; 5] = ["entity_type", "name", "label", "description", "fields"];
pub const FIELD_KEYS: [&str; 8] = [
    "name",
    "label",
    "description",
    "field_type",
    "required",
    "cardinality",
    "settings",
    "per_language",
];
pub const PAGINATED_KEYS: [&str; 4] = ["items", "total", "limit", "offset"];

/// An article created directly (bypassing HTTP) owned by `owner`.
pub async fn article(
    ctx: &AppContext,
    title: &str,
    published: bool,
    owner: Option<&User>,
) -> Entity {
    ctx.entities
        .create(
            NewEntity::new(
                name("content"),
                name("article"),
                EntityData::new(title)
                    .published(published)
                    .owner(owner.map(|u| u.id))
                    .field("body", json!("Body text")),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("article created")
}

/// The files of a minimal plugin draft whose `plugin.toml` passes the plugin host's
/// manifest validation (the assistant checks drafts with it).
pub fn plugin_files(id: &str) -> Vec<(String, String)> {
    vec![
        (
            "plugin.toml".to_owned(),
            format!(
                "id = \"{id}\"\nname = \"Greeter\"\nversion = \"0.1.0\"\napi_version = \"0.3\"\n\
                 capabilities = [\"log\"]\n"
            ),
        ),
        ("src/lib.rs".to_owned(), "// minimal plugin\n".to_owned()),
    ]
}

/// The page Plugins, with everything the page of each plugin says about it in its line's place.
#[allow(dead_code)] // Not every test file administers plugins.
pub async fn plugins(client: &mut TestClient) -> Page {
    let mut list = page(client, "/admin/plugins", "Admin/Plugins/Index").await;
    let rows = list.props["plugins"].as_array().cloned().expect("a list");
    let (mut formats, mut connections) = (serde_json::Map::new(), serde_json::Map::new());
    for (at, row) in rows.iter().enumerate() {
        let id = row["id"].as_str().expect("an id");
        let shown = page(
            client,
            &format!("/admin/plugins/{id}"),
            "Admin/Plugins/Show",
        )
        .await;
        for name in ["id", "name", "version", "description", "status"] {
            assert_eq!(row[name], shown.props["plugin"][name], "the line of {id}");
        }
        list.props["plugins"][at] = shown.props["plugin"].clone();
        if let Some(format) = shown.props.get("chosen_format") {
            formats.insert(id.to_owned(), format.clone());
        }
        if let Some(shown) = shown.props.get("connections") {
            connections.insert(id.to_owned(), shown.clone());
        }
    }
    list.props.insert("chosen_formats".into(), formats.into());
    list.props.insert("connections".into(), connections.into());
    list
}
