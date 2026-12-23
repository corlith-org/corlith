//! The sixty-sixth review through HTTP, on every backend. Exploit tests first (docs/AGENTS.md
//! rule 11): no signed address, whenever it was made, outlasts what a card shows (BG3); whoever
//! sees a file through a card only is told neither its uploaded name nor when it came (BG4).

mod common;
mod common_card;
#[allow(dead_code)]
mod common_picture;

use axum::http::StatusCode;
use common::*;
use common_card::*;
use corlith_auth::UserStatus;
use corlith_db::Db;
use corlith_kernel::cards::{self, Audience};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::media::MEDIA_UPLOAD;
use serde_json::{Value, json};

fn id_of(file: &Value) -> String {
    file["id"].as_str().expect("an id").to_owned()
}

fn medium(file: &Value) -> String {
    file["renditions"]["medium"]
        .as_str()
        .expect("a rendition")
        .to_owned()
}

/// BG3. Exploit: the uploader of a portrait asks for a signed address of it and hands it on; the
/// card is turned off or the account blocked, and the address goes on answering anyone.
#[corlith_db::test]
async fn bg3_no_signed_address_outlasts_a_card(db: Db) {
    let app = api_app(db).await;
    let ctx = app.context();
    role(
        ctx,
        "portraits",
        &["admin.access", MEDIA_UPLOAD, cards::CARDS_PUBLISH_OWN],
    )
    .await;
    portrait_audience(ctx, Audience::Public).await;
    let ada = user(ctx, "ada", &["portraits"]).await;
    let mut owner = login(&app, "ada").await;
    let mut visitor = visitor(&app).await;
    let file = id_of(&file_of(&upload(&mut owner, OWN_FILES, 8, None).await));
    let described = format!("/api/v1/files/{file}");
    // Before the card shows it, it is a private file like any other.
    let early = medium(&owner.get(&described).await.json());
    assert!(early.contains("sig="), "{early}");
    assert_eq!(visitor.get(&early).await.status, StatusCode::OK);
    let record = ctx
        .media
        .files()
        .get(file.parse().expect("an id"))
        .await
        .expect("the file");
    let query = ctx
        .media
        .media()
        .server
        .signed_query(&record, chrono::Utc::now() + chrono::TimeDelta::minutes(30))
        .expect("signed");
    let original = format!("/files/{file}?{query}");
    assert_eq!(visitor.get(&original).await.status, StatusCode::OK);

    save_card(&mut owner, true, Some(&file)).await;
    // Its uploader is given nothing signed any more: by the web API, the library or the file's
    // own page.
    let now = medium(&owner.get(&described).await.json());
    assert_eq!(now, format!("/files/renditions/medium/{file}"));
    let list = page(&mut owner, "/admin/media", "Admin/Media/Index").await;
    assert_eq!(medium(&list.props["files"]["items"][0]), now);
    let show = format!("/admin/media/{file}");
    let show = page(&mut owner, &show, "Admin/Media/Show").await;
    assert_eq!(medium(&show.props["file"]), now);
    // The same picture uploaded again is that file.
    let again = file_of(&upload(&mut owner, "/admin/media", 8, Some("private")).await);
    assert_eq!(id_of(&again), file);
    assert_eq!(medium(&again), now);
    // What was signed before answers as the card does, and a forged signature as ever.
    let forged = format!("{early}0");
    for address in [&early, &original] {
        let answered = visitor.get(address).await;
        assert_eq!(answered.status, StatusCode::OK);
        assert_eq!(
            answered.header("cache-control"),
            Some("private, no-store"),
            "{address}"
        );
    }
    assert_eq!(visitor.get(&forged).await.status, StatusCode::FORBIDDEN);
    save_card(&mut owner, false, Some(&file)).await;
    for address in [&early, &original] {
        assert_eq!(visitor.get(address).await.status, StatusCode::NOT_FOUND);
        assert_eq!(owner.get(address).await.status, StatusCode::OK);
    }
    assert_eq!(visitor.get(&forged).await.status, StatusCode::FORBIDDEN);
    save_card(&mut owner, true, Some(&file)).await;
    assert_eq!(visitor.get(&early).await.status, StatusCode::OK);
    portrait_audience(ctx, Audience::Administrators).await;
    assert_eq!(visitor.get(&early).await.status, StatusCode::NOT_FOUND);
    portrait_audience(ctx, Audience::Public).await;
    governance::set_user_status(ctx, &Actor::testing_operator(), ada.id, UserStatus::Blocked)
        .await
        .expect("blocked");
    for address in [&early, &original] {
        assert_eq!(visitor.get(address).await.status, StatusCode::NOT_FOUND);
    }
}

/// BG3. An item that shows the same private file hands out nothing signed for it either, and the
/// library asks once for a page of files, not once for each.
#[corlith_db::test]
async fn bg3_items_and_lists_sign_nothing_a_card_shows(db: Db) {
    let app = api_app(db).await;
    let ctx = app.context();
    role(
        ctx,
        "portraits",
        &["admin.access", MEDIA_UPLOAD, cards::CARDS_PUBLISH_OWN],
    )
    .await;
    portrait_audience(ctx, Audience::Public).await;
    let ada = user(ctx, "ada", &["portraits"]).await;
    let mut owner = login(&app, "ada").await;
    let file = id_of(&file_of(&upload(&mut owner, OWN_FILES, 8, None).await));
    save_card(&mut owner, true, Some(&file)).await;
    let other = id_of(&file_of(&upload(&mut owner, OWN_FILES, 9, None).await));
    let mut subtype = ctx
        .subtypes
        .get(&name("content"), &name("article"))
        .await
        .expect("articles");
    subtype.fields.push(corlith_entity::FieldDefinition::new(
        name("cover"),
        "Cover",
        name("image"),
    ));
    for (file, signed) in [(&file, false), (&other, true)] {
        let Value::Object(fields) = json!({ "cover": { "file_id": file, "alt": "Ada" } }) else {
            unreachable!()
        };
        let listed = ctx
            .media
            .page_media(&subtype, &fields)
            .await
            .expect("page media");
        assert!(listed.private, "an item with a private file is not cached");
        let address = medium(&listed.files[file.as_str()]);
        assert_eq!(address.contains("sig="), signed, "{address}");
        assert_eq!(listed.files[file.as_str()]["filename"], "file.png");
        assert!(listed.files[file.as_str()]["created_at"].is_string());
    }
    let ada = ctx
        .access
        .principal_for(Some(ada.id))
        .await
        .expect("a principal");
    let (_, two) = corlith_db::testing::count(ctx.media.library(&ada, 0)).await;
    for side in 10..14 {
        file_of(&upload(&mut owner, OWN_FILES, side, None).await);
    }
    let (six, reads) = corlith_db::testing::count(ctx.media.library(&ada, 0)).await;
    assert_eq!(six.expect("listed").0.len(), 6);
    assert_eq!(reads, two, "the library asks once for a page of files");
}

/// BG4. Exploit: a card under a pen name shows a portrait uploaded as `ada-byron.png`; its page,
/// the web API and the download tell every visitor that name, and when it was uploaded.
#[corlith_db::test]
async fn bg4_a_card_does_not_tell_the_name_of_the_uploaded_file(db: Db) {
    let app = api_app(db).await;
    let ctx = app.context();
    role(
        ctx,
        "portraits",
        &["admin.access", MEDIA_UPLOAD, cards::CARDS_PUBLISH_OWN],
    )
    .await;
    portrait_audience(ctx, Audience::Public).await;
    let ada = user(ctx, "ada", &["portraits"]).await;
    let mut owner = login(&app, "ada").await;
    let mut visitor = visitor(&app).await;
    // From the card's own form the name is not even stored, nor recorded in the audit log.
    let taken = upload_named(&mut owner, OWN_FILES, "ada-byron.PNG", 8, None).await;
    assert!(!taken.text().contains("byron"), "{}", taken.text());
    let taken = id_of(&file_of(&taken));
    let stored = ctx
        .media
        .files()
        .get(taken.parse().expect("an id"))
        .await
        .expect("the file");
    assert_eq!(stored.filename, "file.png");
    // What is no picture is refused for what it is, whatever its name.
    let wrong = upload_named(&mut owner, OWN_FILES, "ada-byron.pdf", 8, None).await;
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);
    let audited = governance::audit_log(
        ctx,
        &governance::AuditQuery {
            action: Some("media.upload".to_owned()),
            limit: 50,
            ..Default::default()
        },
    )
    .await
    .expect("audit")
    .entries;
    assert!(audited.len() >= 4, "{audited:?}");
    assert!(!format!("{audited:?}").contains("byron"));

    // A file from the library keeps its name there, and tells it to nobody through the card.
    let named = file_of(
        &upload_named(
            &mut owner,
            "/admin/media",
            "ada-byron.png",
            9,
            Some("private"),
        )
        .await,
    );
    assert_eq!(named["filename"], "ada-byron.png");
    let file = id_of(&named);
    // The same picture again from the card's form is that file: still not named.
    let again = upload_named(&mut owner, OWN_FILES, "me.png", 9, None).await;
    assert!(!again.text().contains("byron"), "{}", again.text());
    assert_eq!(id_of(&file_of(&again)), file);
    save_card(&mut owner, true, Some(&file)).await;
    let card = cards::card_id(ctx, ada.id)
        .await
        .expect("reads")
        .expect("a card");
    let shown = page(&mut visitor, &cards::page_path(card), "Site/Card").await;
    let on_page = &shown.props["media"][&file];
    let described = visitor.get(&format!("/api/v1/files/{file}")).await.json();
    for view in [on_page, &described] {
        assert_eq!(view["filename"], "file.png");
        assert_eq!(view["created_at"], Value::Null);
        assert_eq!(view["mime"], "image/png");
    }
    let every = serde_json::to_string(&shown.props).expect("json");
    assert!(!every.contains("byron"), "{every}");
    for path in [
        format!("/files/{file}"),
        format!("/files/renditions/medium/{file}"),
    ] {
        let answered = visitor.get(&path).await;
        assert_eq!(answered.status, StatusCode::OK);
        let disposition = answered.header("content-disposition").expect("a name");
        assert_eq!(
            disposition, "inline; filename=\"file.png\"; filename*=UTF-8''file.png",
            "{path}"
        );
        assert_eq!(answered.header("last-modified"), None, "{path}");
        assert!(answered.header("etag").is_some(), "{path}");
        // Its uploader sees it as any file of its own.
        let answered = owner.get(&path).await;
        let disposition = answered.header("content-disposition").expect("a name");
        assert!(disposition.contains("ada-byron.png"), "{disposition}");
        assert!(answered.header("last-modified").is_some(), "{path}");
    }
    let own = owner.get(&format!("/api/v1/files/{file}")).await.json();
    assert_eq!(own["filename"], "ada-byron.png");
    assert!(own["created_at"].is_string());
}
