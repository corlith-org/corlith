//! Accounts with a portrait on their card, for the tests of the account cards' reviews.
#![allow(dead_code)] // each test binary uses a different subset

use axum::body::Body;
use axum::http::{Method, StatusCode};
use corlith_auth::User;
use corlith_db::Db;
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::cards::{self, Audience, CardSettings, Pages};
use corlith_kernel::governance::Actor;
use corlith_kernel::media::MEDIA_UPLOAD;
use corlith_kernel::{App, AppContext};
use serde_json::{Value, json};

use super::common::*;
use super::common_picture;

pub const FORM: &str = "/admin/account/card";
pub const OWN_FILES: &str = "/admin/account/card/files";
pub const BOUNDARY: &str = "corlith-card-boundary";

pub async fn api_app(db: Db) -> App {
    app_with(db, |builder| {
        builder.settings(|settings| settings.api.enabled = true)
    })
    .await
}

pub async fn portrait_audience(ctx: &AppContext, audience: Audience) {
    cards::save_settings(
        ctx,
        &Actor::testing_operator(),
        CardSettings {
            pages: Pages::Chosen,
            bylines: false,
            fields: [("portrait".to_owned(), audience)].into(),
        },
    )
    .await
    .expect("card settings");
}

/// Upload a picture (one per `side`) to `path`, asking for `visibility`.
pub async fn upload(
    client: &mut TestClient,
    path: &str,
    side: u32,
    visibility: Option<&str>,
) -> TestResponse {
    upload_named(client, path, "me.png", side, visibility).await
}

/// [`upload`] of a picture called `filename`.
pub async fn upload_named(
    client: &mut TestClient,
    path: &str,
    filename: &str,
    side: u32,
    visibility: Option<&str>,
) -> TestResponse {
    let mut body = Vec::new();
    if let Some(visibility) = visibility {
        body.extend_from_slice(
            format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"visibility\"\r\n\r\n{visibility}\r\n")
                .as_bytes(),
        );
    }
    body.extend_from_slice(
        format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: image/png\r\n\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(&common_picture::palette_png(side));
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    let request = corlith_http::testing::request(Method::POST, path)
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header("accept", "application/json")
        .body(Body::from(body))
        .expect("request");
    client.send(request).await
}

pub fn file_of(response: &TestResponse) -> Value {
    assert_eq!(response.status, StatusCode::CREATED, "{}", response.text());
    response.json()["file"].clone()
}

/// The account's own card saved through its form, with `portrait`.
pub async fn save_card(client: &mut TestClient, published: bool, portrait: Option<&str>) {
    let form = page(client, FORM, "Admin/People/Card").await;
    let mut body = json!({
        "title": "Ada Lovelace",
        "published": published,
        "fields": { "portrait": portrait.map(|id| json!({ "file_id": id, "alt": "Ada" })) },
        "agreed": form.props["card_settings"]["terms"],
    });
    if let Some(revision) = form.props["entity"]["revision_id"].as_str() {
        body["revision_id"] = json!(revision);
    }
    let response = send(client, Method::PUT, FORM, body, FORM).await;
    let next = client.follow(&response, true).await.page();
    assert_eq!(next.props["errors"], json!({}), "the card is saved");
}

/// Everything that serves the portrait's bytes or describes it.
pub fn addresses(id: &str) -> [String; 3] {
    [
        format!("/files/{id}"),
        format!("/files/renditions/medium/{id}"),
        format!("/api/v1/files/{id}"),
    ]
}

/// The one status every address of the portrait answers `client` with.
pub async fn answer(client: &mut TestClient, id: &str) -> StatusCode {
    let mut all = Vec::new();
    for path in addresses(id) {
        let response = client.get(&path).await;
        if response.status == StatusCode::OK && path.starts_with("/files/") {
            assert_eq!(
                response.header("cache-control"),
                Some("private, no-store"),
                "{path}: no cache keeps a picture that may be withdrawn"
            );
        }
        all.push(response.status);
    }
    assert!(
        all.iter().all(|status| *status == all[0]),
        "the addresses of the portrait differ: {all:?}"
    );
    all[0]
}

pub struct Portrait {
    pub app: App,
    pub ada: User,
    pub client: TestClient,
    pub file: String,
}

/// Ada, outside the admin area, with a public card and a public portrait uploaded from her own
/// form.
pub async fn portrait(db: Db) -> Portrait {
    portrait_on(api_app(db).await).await
}

/// [`portrait`] on a site that is there already, with the web API on.
pub async fn portrait_on(app: App) -> Portrait {
    let ctx = app.context();
    role(ctx, "portraits", &[MEDIA_UPLOAD, cards::CARDS_PUBLISH_OWN]).await;
    portrait_audience(ctx, Audience::Public).await;
    let ada = user(ctx, "ada", &["portraits"]).await;
    let mut client = login(&app, "ada").await;
    let form = page(&mut client, FORM, "Admin/People/Card").await;
    assert_eq!(form.props["upload"]["allowed"], true);
    assert_eq!(form.props["upload"]["url"], OWN_FILES);
    assert_eq!(form.props["upload"]["visibility"], "private");
    assert_eq!(form.props["kept_versions"], 4);
    // Private whatever the request asks for.
    let file = file_of(&upload(&mut client, OWN_FILES, 8, Some("public")).await);
    assert_eq!(file["visibility"], "private");
    let file = file["id"].as_str().expect("an id").to_owned();
    save_card(&mut client, true, Some(&file)).await;
    Portrait {
        app,
        ada,
        client,
        file,
    }
}
