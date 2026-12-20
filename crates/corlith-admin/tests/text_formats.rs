//! Formatted text through the admin, end to end: the `Admin/TextFormats/*` pages (restricted
//! `text.administer`, changes audited, widening for administrators only, who may use a
//! format as a grant), the content form's format picker and the checks on create and update,
//! the server-rendered preview (same permission, CSRF, rate limit), stored-XSS attempts
//! through the form checked on the public page's rendered tree, teasers, and the content
//! security policy of every page that can show formatted text.

mod common;

use std::rc::Rc;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_entity::{FieldDefinition, Subtype};
use corlith_http::testing::TestClient;
use corlith_kernel::governance::{Actor, AuditQuery, audit_log};
use corlith_kernel::{App, AppContext};
use html5ever::tendril::TendrilSink;
use html5ever::{LocalName, QualName, ns};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use serde_json::{Value, json};

/// Markup that would run script if any of it survived, in every format's syntax.
const HOSTILE: &str = "Intro **md**\n\n<script>window.pwned=1</script>\
     <img src=x onerror=\"window.pwned=1\"><a href=\"javascript:window.pwned=1\">link</a>\
     <p onclick=\"x()\">kept <strong>bold</strong></p><svg onload=\"window.pwned=1\"></svg>\
     <iframe src=\"javascript:alert(1)\"></iframe>[md](javascript:alert(1))";

const WRITER: [&str; 3] = [
    "admin.access",
    "content.note.create",
    "content.note.edit_any",
];

/// A `note` subtype with a formatted-text `body`.
async fn notes(ctx: &AppContext) {
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("note"), "Note").with_field(FieldDefinition::new(
                name("body"),
                "Body",
                name("formatted_text"),
            )),
        )
        .await
        .expect("subtype");
}

fn parse(html: &str, context: &str) -> RcDom {
    html5ever::parse_fragment(
        RcDom::default(),
        Default::default(),
        QualName::new(None, ns!(html), LocalName::from(context)),
        Vec::new(),
        true,
    )
    .one(html)
}

fn walk(dom: &RcDom, mut visit: impl FnMut(&str, &[(String, String)])) {
    let mut stack: Vec<Handle> = vec![Rc::clone(&dom.document)];
    while let Some(node) = stack.pop() {
        if let NodeData::Element { name, attrs, .. } = &node.data {
            let attrs: Vec<(String, String)> = attrs
                .borrow()
                .iter()
                .map(|a| (a.name.local.to_string(), a.value.to_string()))
                .collect();
            let local = if name.ns == ns!(html) {
                name.local.to_string()
            } else {
                format!("foreign:{}", name.local)
            };
            visit(&local, &attrs);
        }
        stack.extend(node.children.borrow().iter().cloned());
    }
}

/// What in `html` (as element content, parsed as a browser does) could run script.
fn script_in(html: &str) -> Vec<String> {
    let mut found = Vec::new();
    walk(&parse(html, "div"), |element, attrs| {
        if element.starts_with("foreign:")
            || matches!(
                element,
                "script" | "style" | "iframe" | "object" | "embed" | "base"
            )
        {
            found.push(format!("element {element}"));
        }
        for (name, value) in attrs {
            let value = value.trim().to_ascii_lowercase();
            if name.starts_with("on")
                || value.starts_with("javascript:")
                || value.starts_with("data:")
            {
                found.push(format!("{element} {name}={value}"));
            }
        }
    });
    found
}

async fn create_note(client: &mut TestClient, format: &str, value: &str) -> axum::http::StatusCode {
    send(
        client,
        Method::POST,
        "/admin/content/content/new/note",
        json!({
            "title": format!("Note in {format}"),
            "published": true,
            "fields": { "body": { "value": value, "format": format } },
        }),
        "/admin/content/content/new/note",
    )
    .await
    .status
}

async fn note_id(ctx: &AppContext, title: &str) -> uuid::Uuid {
    // Unrestricted: the test reads what was stored.
    let query = corlith_entity::EntityQuery::new(name("content"))
        .title_contains(title)
        .with_context(corlith_kernel::access::plugin_context(&name("tests")));
    let page = ctx.entities.query(&query).await.expect("query");
    page.items.first().expect("created").id
}

fn script_src(csp: &str) -> &str {
    csp.split(';')
        .map(str::trim)
        .find(|directive| directive.starts_with("script-src"))
        .expect("script-src")
}

#[corlith_db::test]
async fn the_formats_pages_list_and_show_each_format(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let index = page(&mut root, "/admin/text-formats", "Admin/TextFormats/Index").await;
    assert_props(&index, &["formats"]);
    let formats = index.props["formats"].as_array().expect("list");
    let names: Vec<&str> = formats.iter().filter_map(|f| f["name"].as_str()).collect();
    assert_eq!(names, ["basic", "markdown", "plain", "rich"]);
    assert_keys(
        &formats[0],
        &[
            "name",
            "label",
            "version",
            "restricted",
            "trusted_only",
            "filters",
            "elements",
            "roles",
        ],
    );
    assert_eq!(formats[0]["restricted"], json!(false));
    assert_eq!(formats[3]["restricted"], json!(true));
    assert!(
        formats[0]["roles"]
            .as_array()
            .expect("roles")
            .contains(&json!("authenticated"))
    );

    let form = page(
        &mut root,
        "/admin/text-formats/rich",
        "Admin/TextFormats/Form",
    )
    .await;
    assert_props(
        &form,
        &[
            "format",
            "restricted",
            "permission",
            "roles",
            "universe",
            "can_loosen",
            "confirm_restricted_roles",
        ],
    );
    assert_eq!(form.props["format"]["name"], json!("rich"));
    // The permission its roles are granted, named as on the permissions page (H6).
    assert_keys(
        &form.props["permission"],
        &["id", "title", "declared_title"],
    );
    assert_eq!(
        form.props["permission"]["id"],
        json!("text.format.rich.use")
    );
    assert_eq!(form.props["can_loosen"], json!(true));
    assert_keys(
        &form.props["universe"],
        &[
            "elements",
            "global_attributes",
            "url_schemes",
            "filters",
            "image_hosts",
            "max_image_dimension",
            "limits_ceiling",
        ],
    );
    let anonymous = form.props["roles"]
        .as_array()
        .expect("roles")
        .iter()
        .find(|role| role["name"] == json!("anonymous"))
        .expect("anonymous")
        .clone();
    assert!(anonymous["unavailable"].is_string(), "{anonymous}");
    assert_eq!(
        root.inertia_get("/admin/text-formats/nope").await.status,
        StatusCode::NOT_FOUND
    );
}

#[corlith_db::test]
async fn saving_a_format_is_audited_and_widening_needs_an_administrator(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "typesetter", &["admin.access", "text.administer"]).await;
    user(ctx, "tess", &["typesetter"]).await;
    let mut tess = login(&app, "tess").await;
    let form = page(
        &mut tess,
        "/admin/text-formats/basic",
        "Admin/TextFormats/Form",
    )
    .await;
    assert_eq!(form.props["can_loosen"], json!(false));
    let mut format = form.props["format"].clone();
    let path = "/admin/text-formats/basic";
    let body = |format: &Value| {
        json!({
            "label": format["label"],
            "filters": format["filters"],
            "policy": format["policy"],
            "limits": format["limits"],
            "trusted_only": format["trusted_only"],
        })
    };

    // Narrowing: allowed, flashed, audited.
    format["label"] = json!("Simple HTML");
    format["policy"]["elements"]
        .as_object_mut()
        .expect("elements")
        .remove("h6");
    let saved = send(&mut tess, Method::PUT, path, body(&format), path).await;
    assert_redirect(&saved, 303, path);
    let stored = ctx.text.format("basic").await.expect("format");
    assert_eq!(stored.format().label, "Simple HTML");
    assert!(!stored.format().policy.elements.contains_key("h6"));
    let entries = audit_log(
        ctx,
        &AuditQuery {
            action: Some("text.format.update".into()),
            limit: 5,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].actor_name, "tess");

    // Widening: refused for the limited administrator, allowed for an administrator.
    format["policy"]["elements"]["img"] = json!(["src", "alt"]);
    let refused = send(&mut tess, Method::PUT, path, body(&format), path).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert!(
        !ctx.text
            .format("basic")
            .await
            .expect("format")
            .format()
            .policy
            .elements
            .contains_key("img")
    );
    let mut root = login(&app, "root").await;
    let widened = send(&mut root, Method::PUT, path, body(&format), path).await;
    let flash = flash_after(&mut root, &widened).await;
    assert!(flash.iter().any(|m| m.contains("`img`")), "{flash:?}");
    // Nothing outside the reviewed universe can be asked for.
    format["policy"]["elements"]["script"] = json!([]);
    let invalid = send(&mut root, Method::PUT, path, body(&format), path).await;
    let errors = errors_after(&mut root, &invalid, path).await;
    assert!(
        errors["format"]
            .as_str()
            .unwrap_or_default()
            .contains("script"),
        "{errors}"
    );
    // A format without `text.administer`: refused.
    role(ctx, "staff", &["admin.access"]).await;
    user(ctx, "stan", &["staff"]).await;
    let mut stan = login(&app, "stan").await;
    let denied = send(&mut stan, Method::PUT, path, body(&format), path).await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
}

#[corlith_db::test]
async fn who_may_use_a_format_is_a_grant_under_the_restricted_rules(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "editor", &["admin.access"]).await;
    let mut root = login(&app, "root").await;
    let path = "/admin/text-formats/rich/roles";
    let saved = send(
        &mut root,
        Method::PUT,
        path,
        json!({ "roles": ["editor"] }),
        "/admin/text-formats/rich",
    )
    .await;
    assert_redirect(&saved, 303, "/admin/text-formats/rich");
    assert!(
        ctx.roles
            .permissions_of("editor")
            .await
            .expect("grants")
            .contains(&"text.format.rich.use".to_owned())
    );
    // Rich is restricted: every signed-in user only with confirmation, visitors never.
    let unconfirmed = send(
        &mut root,
        Method::PUT,
        path,
        json!({ "roles": ["editor", "authenticated"] }),
        "/admin/text-formats/rich",
    )
    .await;
    let errors = errors_after(&mut root, &unconfirmed, "/admin/text-formats/rich").await;
    assert!(errors["confirm_restricted"].is_string(), "{errors}");
    let anonymous = send(
        &mut root,
        Method::PUT,
        path,
        json!({ "roles": ["anonymous"] }),
        "/admin/text-formats/rich",
    )
    .await;
    assert_eq!(anonymous.status.as_u16(), 303);
    assert!(
        !ctx.roles
            .permissions_of("anonymous")
            .await
            .expect("grants")
            .contains(&"text.format.rich.use".to_owned())
    );
    // A limited administrator of formats cannot grant a restricted permission.
    role(
        ctx,
        "typesetter",
        &["admin.access", "text.administer", "role.administer"],
    )
    .await;
    user(ctx, "tess", &["typesetter"]).await;
    let mut tess = login(&app, "tess").await;
    let refused = send(
        &mut tess,
        Method::PUT,
        "/admin/text-formats/markdown/roles",
        json!({ "roles": ["editor"] }),
        "/admin/text-formats/markdown",
    )
    .await;
    assert_ne!(refused.status.as_u16(), 302);
    assert!(
        !ctx.roles
            .permissions_of("editor")
            .await
            .expect("grants")
            .contains(&"text.format.markdown.use".to_owned())
    );
}

#[corlith_db::test]
async fn the_content_form_offers_permitted_formats_and_saves_check_them(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    notes(ctx).await;
    role(ctx, "writer", &WRITER).await;
    user(ctx, "wendy", &["writer"]).await;
    let mut wendy = login(&app, "wendy").await;
    let form = page(
        &mut wendy,
        "/admin/content/content/new/note",
        "Admin/Content/Form",
    )
    .await;
    let formats = form.props["text_formats"].as_array().expect("formats");
    let permitted: Vec<(&str, bool)> = formats
        .iter()
        .map(|f| {
            (
                f["name"].as_str().unwrap_or_default(),
                f["permitted"].as_bool().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        permitted,
        [
            ("basic", true),
            ("markdown", false),
            ("plain", true),
            ("rich", false)
        ]
    );
    assert_keys(&formats[0], &["name", "label", "permitted"]);

    // Create: a format the writer may not use is a form error on the field.
    let path = "/admin/content/content/new/note";
    let refused = send(
        &mut wendy,
        Method::POST,
        path,
        json!({ "title": "Rich", "fields": { "body": { "value": "<p>x</p>", "format": "rich" } } }),
        path,
    )
    .await;
    let errors = errors_after(&mut wendy, &refused, path).await;
    assert!(
        errors["fields.body"]
            .as_str()
            .unwrap_or_default()
            .contains("may not use"),
        "{errors}"
    );
    assert_eq!(
        create_note(&mut wendy, "basic", "<p>Fine</p>").await,
        StatusCode::FOUND
    );
    // Update: the same rule.
    let id = note_id(ctx, "Note in basic").await;
    let edit = page(
        &mut wendy,
        &format!("/admin/content/content/{id}/edit"),
        "Admin/Content/Form",
    )
    .await;
    let revision = edit.props["entity"]["revision_id"].clone();
    let edit_path = format!("/admin/content/content/{id}/edit");
    let refused = send(
        &mut wendy,
        Method::PUT,
        &format!("/admin/content/content/{id}"),
        json!({
            "title": "Note in basic",
            "revision_id": revision,
            "fields": { "body": { "value": "# x", "format": "markdown" } },
        }),
        &edit_path,
    )
    .await;
    let errors = errors_after(&mut wendy, &refused, &edit_path).await;
    assert!(errors["fields.body"].is_string(), "{errors}");
}

#[corlith_db::test]
async fn stored_xss_through_the_form_never_reaches_a_page_as_script(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    notes(ctx).await;
    let mut root = login(&app, "root").await;
    for (format, kept) in [
        ("plain", "&lt;p onclick"),
        ("basic", "<strong>bold</strong>"),
        ("rich", "<strong>bold</strong>"),
        ("markdown", "<strong>md</strong>"),
    ] {
        assert_eq!(
            create_note(&mut root, format, HOSTILE).await,
            StatusCode::FOUND
        );
        let id = note_id(ctx, &format!("Note in {format}")).await;
        let path = format!("/content/{id}");
        let mut anonymous = visitor(&app).await;
        // The page props: the rendered body is the typed prop, sanitised.
        let page = page(&mut anonymous, &path, "Site/Entity").await;
        let html = page.props["markup"][format!("{id}:body:0:full")]["safe_html"]
            .as_str()
            .unwrap_or_else(|| panic!("{format}: {}", page.props["markup"]));
        assert!(
            script_in(html).is_empty(),
            "{format}: {:?}",
            script_in(html)
        );
        assert!(html.contains(kept), "{format}: {html}");
        // The full HTML document: no element carries a handler, and the text is inside no
        // script but the page data (JSON, which the browser never runs).
        let full = anonymous.get(&path).await;
        assert_eq!(full.status, StatusCode::OK);
        let document =
            html5ever::parse_document(RcDom::default(), Default::default()).one(full.text());
        let mut handlers = Vec::new();
        walk(&document, |element, attrs| {
            for (name, _) in attrs {
                if name.starts_with("on") {
                    handlers.push(format!("{element} {name}"));
                }
            }
        });
        assert!(handlers.is_empty(), "{format}: {handlers:?}");
        let mut stack: Vec<Handle> = vec![Rc::clone(&document.document)];
        while let Some(node) = stack.pop() {
            if let NodeData::Element { name, attrs, .. } = &node.data
                && &*name.local == "script"
            {
                let json = attrs
                    .borrow()
                    .iter()
                    .any(|a| &*a.name.local == "type" && &*a.value == "application/json");
                let text: String = node
                    .children
                    .borrow()
                    .iter()
                    .filter_map(|child| match &child.data {
                        NodeData::Text { contents } => Some(contents.borrow().to_string()),
                        _ => None,
                    })
                    .collect();
                assert!(
                    json || !text.contains("pwned"),
                    "{format}: the text reached a script: {text}"
                );
            }
            stack.extend(node.children.borrow().iter().cloned());
        }
    }
    // The front page's teasers are the same typed, sanitised prop.
    let home = page(&mut visitor(&app).await, "/", "Site/Home").await;
    let teasers = home.props["markup"].as_object().expect("markup");
    assert!(!teasers.is_empty(), "{}", home.props["markup"]);
    for teaser in teasers.values() {
        let teaser = teaser["safe_html"].as_str().expect("html");
        assert!(script_in(teaser).is_empty(), "{teaser}");
    }
}

#[corlith_db::test]
async fn previews_need_the_same_permission_csrf_and_are_rate_limited(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    notes(ctx).await;
    role(ctx, "writer", &WRITER).await;
    user(ctx, "wendy", &["writer"]).await;
    let mut wendy = login(&app, "wendy").await;
    let path = "/admin/text/preview";
    let ok = wendy
        .post_json(path, &json!({ "format": "basic", "value": HOSTILE }))
        .await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.text());
    let body: Value = serde_json::from_slice(&ok.body).expect("json");
    assert_keys(&body, &["html"]);
    assert_keys(&body["html"], &["safe_html"]);
    let html = body["html"]["safe_html"].as_str().expect("html");
    assert!(script_in(html).is_empty(), "{html}");
    assert!(html.contains("<strong>bold</strong>"), "{html}");
    // The CSP of the answer forbids inline script.
    let csp = ok.header("content-security-policy").expect("csp");
    assert!(!script_src(csp).contains("unsafe-inline"), "{csp}");

    let rich = wendy
        .post_json(path, &json!({ "format": "rich", "value": "<p>x</p>" }))
        .await;
    assert_eq!(rich.status, StatusCode::FORBIDDEN);
    let unknown = wendy
        .post_json(path, &json!({ "format": "fancy", "value": "x" }))
        .await;
    assert_eq!(unknown.status, StatusCode::UNPROCESSABLE_ENTITY);
    let forged = wendy
        .send_without_xsrf(corlith_http::testing::json_request(
            Method::POST,
            path,
            &json!({ "format": "basic", "value": "x" }),
        ))
        .await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    let mut anonymous = visitor(&app).await;
    let refused = anonymous
        .post_json(path, &json!({ "format": "basic", "value": "x" }))
        .await;
    assert!(
        matches!(refused.status.as_u16(), 401 | 302 | 303),
        "{}",
        refused.status
    );

    // Rate-limited per account (the first answered preview above counted).
    let mut statuses = Vec::new();
    for _ in 0..12 {
        statuses.push(
            wendy
                .post_json(path, &json!({ "format": "basic", "value": "x" }))
                .await
                .status,
        );
    }
    assert!(
        statuses.contains(&StatusCode::UNPROCESSABLE_ENTITY),
        "{statuses:?}"
    );
    // Another account has its own budget.
    user(ctx, "walt", &["writer"]).await;
    let mut walt = login(&app, "walt").await;
    assert_eq!(
        walt.post_json(path, &json!({ "format": "basic", "value": "x" }))
            .await
            .status,
        StatusCode::OK
    );
}

async fn csp_of(client: &mut TestClient, path: &str, inertia: bool) -> String {
    let response = if inertia {
        client.inertia_get(path).await
    } else {
        client.get(path).await
    };
    assert_eq!(response.status, StatusCode::OK, "{path}");
    response
        .header("content-security-policy")
        .unwrap_or_else(|| panic!("{path} has no CSP"))
        .to_owned()
}

async fn csp_app(db: Db) -> App {
    app_with(db, |builder| {
        builder.settings(|settings| settings.text.image_hosts = vec!["img.example.org".into()])
    })
    .await
}

#[corlith_db::test]
async fn every_page_that_shows_formatted_text_forbids_inline_script(db: Db) {
    let app = csp_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    notes(ctx).await;
    let mut root = login(&app, "root").await;
    assert_eq!(
        create_note(&mut root, "basic", "<p>x</p>").await,
        StatusCode::FOUND
    );
    let id = note_id(ctx, "Note in basic").await;
    let mut anonymous = visitor(&app).await;
    let mut policies = Vec::new();
    for inertia in [false, true] {
        policies.push(csp_of(&mut anonymous, &format!("/content/{id}"), inertia).await);
        policies.push(csp_of(&mut anonymous, "/", inertia).await);
        policies.push(
            csp_of(
                &mut root,
                &format!("/admin/content/content/{id}/edit"),
                inertia,
            )
            .await,
        );
        policies.push(csp_of(&mut root, "/admin/content/content/new/note", inertia).await);
        policies.push(csp_of(&mut root, "/admin/text-formats/basic", inertia).await);
    }
    for csp in &policies {
        let script = script_src(csp);
        // No inline script and no inline event handlers: neither keyword is present (a
        // nonce, present only with the development server, admits only nonce-bearing
        // script elements, never attributes).
        assert!(script.contains("'self'"), "{csp}");
        for keyword in ["'unsafe-inline'", "'unsafe-hashes'", "'unsafe-eval'", "*"] {
            assert!(!script.contains(keyword), "{keyword} in {csp}");
        }
        assert!(csp.contains("object-src 'none'"), "{csp}");
        assert!(csp.contains("base-uri 'self'"), "{csp}");
        // Images: the site's own and the hosts `text.image_hosts` lists (eighth review Y13).
        let img = csp
            .split(';')
            .map(str::trim)
            .find(|d| d.starts_with("img-src"))
            .expect("img-src");
        assert!(img.contains("https://img.example.org"), "{csp}");
    }
}
