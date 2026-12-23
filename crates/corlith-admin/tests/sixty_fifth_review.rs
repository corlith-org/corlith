//! The sixty-fifth review through HTTP, on every backend. Exploit tests first (docs/AGENTS.md
//! rule 11): a portrait is seen by exactly those who may see that field of that card now, at
//! every address of the file (BF1, BF4); one's own portrait is uploaded without the admin area,
//! and nothing else of the media library opens with that (BF3); the card pages hold their own
//! permission checks (BF2); whoever may read a card finds it (BF5).

mod common;
mod common_card;
#[allow(dead_code)]
mod common_picture;

use axum::body::Body;
use axum::http::{Method, StatusCode};
use common::*;
use common_card::*;
use corlith_auth::UserStatus;
use corlith_db::Db;
use corlith_http::testing::TestClient;
use corlith_kernel::cards::{self, Audience, Pages};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::media::{MEDIA_ADMINISTER, MEDIA_UPLOAD};
use serde_json::{Value, json};
use uuid::Uuid;

/// BF1, BF4. Exploit: whoever kept the address of a portrait keeps the picture after its field is
/// made narrower, its card is turned off, its account is blocked or deleted; and a portrait kept
/// private is shown to nobody the card is shown to. The file is seen by exactly those who may see
/// that field of that card now, at every address of it, and nothing signed is given out.
#[corlith_db::test]
async fn bf1_a_portrait_is_seen_exactly_as_far_as_its_card(db: Db) {
    let Portrait {
        app,
        ada,
        client: mut owner,
        file,
    } = portrait(db).await;
    let ctx = app.context();
    role(ctx, "viewer", &["user.view"]).await;
    user(ctx, "viewer", &["viewer"]).await;
    user(ctx, "plain", &[]).await;
    let mut visitor = visitor(&app).await;
    let mut viewer = login(&app, "viewer").await;
    let mut plain = login(&app, "plain").await;
    let card = cards::card_id(ctx, ada.id)
        .await
        .expect("reads")
        .expect("a card");
    // Shown: the page names the file's own addresses, nothing signed; so does the web API.
    let shown = page(&mut visitor, &cards::page_path(card), "Site/Card").await;
    let view = &shown.props["media"][&file];
    assert_eq!(view["url"], format!("/files/{file}"));
    assert_eq!(
        view["renditions"]["medium"],
        format!("/files/renditions/medium/{file}")
    );
    let described = visitor.get(&format!("/api/v1/files/{file}")).await.text();
    for text in [
        serde_json::to_string(&shown.props).expect("json"),
        described,
    ] {
        assert!(!text.contains("sig="), "a signed address is given out");
    }
    for client in [&mut visitor, &mut viewer, &mut plain, &mut owner] {
        assert_eq!(answer(client, &file).await, StatusCode::OK);
    }
    // For the people list's readers, then for the account alone, then public again.
    for (audience, others, readers) in [
        (
            Audience::Administrators,
            StatusCode::NOT_FOUND,
            StatusCode::OK,
        ),
        (Audience::Own, StatusCode::NOT_FOUND, StatusCode::NOT_FOUND),
        (Audience::Public, StatusCode::OK, StatusCode::OK),
    ] {
        portrait_audience(ctx, audience).await;
        assert_eq!(answer(&mut visitor, &file).await, others, "{audience:?}");
        assert_eq!(answer(&mut plain, &file).await, others, "{audience:?}");
        assert_eq!(answer(&mut viewer, &file).await, readers, "{audience:?}");
        assert_eq!(answer(&mut owner, &file).await, StatusCode::OK);
    }
    // A browser that kept the picture's tag is not told that it is still good.
    let etag = visitor
        .get(&format!("/files/{file}"))
        .await
        .header("etag")
        .expect("a tag")
        .to_owned();
    // Turned off by its account.
    save_card(&mut owner, false, Some(&file)).await;
    assert_eq!(answer(&mut visitor, &file).await, StatusCode::NOT_FOUND);
    let again = corlith_http::testing::request(Method::GET, &format!("/files/{file}"))
        .header("if-none-match", etag)
        .body(Body::empty())
        .expect("request");
    assert_eq!(visitor.send(again).await.status, StatusCode::NOT_FOUND);
    save_card(&mut owner, true, Some(&file)).await;
    assert_eq!(answer(&mut visitor, &file).await, StatusCode::OK);
    // Blocked, then deleted.
    let operator = Actor::testing_operator();
    governance::set_user_status(ctx, &operator, ada.id, UserStatus::Blocked)
        .await
        .expect("blocked");
    assert_eq!(answer(&mut visitor, &file).await, StatusCode::NOT_FOUND);
    governance::set_user_status(ctx, &operator, ada.id, UserStatus::Active)
        .await
        .expect("active");
    assert_eq!(answer(&mut visitor, &file).await, StatusCode::OK);
    governance::delete_user(ctx, &operator, ada.id)
        .await
        .expect("deleted");
    for client in [&mut visitor, &mut viewer, &mut plain] {
        assert_eq!(answer(client, &file).await, StatusCode::NOT_FOUND);
    }
}

/// BF1. A portrait taken out of its card is seen by nobody through the earlier versions that
/// still hold it; a picture that published content shows, too, is seen there whatever the card
/// says, and on the card only as far as the card.
#[corlith_db::test]
async fn bf1_earlier_versions_show_nothing_and_content_decides_for_itself(db: Db) {
    use corlith_entity::FieldDefinition;
    let Portrait {
        app,
        ada,
        client: mut owner,
        file: first,
    } = portrait(db).await;
    let ctx = app.context();
    let mut visitor = visitor(&app).await;
    let second = file_of(&upload(&mut owner, OWN_FILES, 9, None).await);
    let second = second["id"].as_str().expect("an id").to_owned();
    save_card(&mut owner, true, Some(&second)).await;
    let card = cards::card_id(ctx, ada.id)
        .await
        .expect("reads")
        .expect("a card");
    let held = ctx.entities.revisions(card).await.expect("revisions");
    assert!(
        serde_json::to_string(&held).expect("json").contains(&first),
        "an earlier version still holds the first portrait"
    );
    assert_eq!(answer(&mut visitor, &first).await, StatusCode::NOT_FOUND);
    assert_eq!(answer(&mut visitor, &second).await, StatusCode::OK);
    // The second one shown by a published article, too.
    let mut subtype = ctx
        .subtypes
        .get(&name("content"), &name("article"))
        .await
        .expect("articles");
    subtype
        .fields
        .push(FieldDefinition::new(name("cover"), "Cover", name("image")));
    ctx.entity_access
        .update_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("articles have a cover");
    let item = article(ctx, "With a picture", true, Some(&ada)).await;
    let root = admin(ctx).await;
    let root_principal = ctx
        .access
        .principal_for(Some(root.id))
        .await
        .expect("an administrator");
    let Value::Object(fields) = json!({ "cover": { "file_id": second, "alt": "Ada" } }) else {
        unreachable!()
    };
    ctx.entity_access
        .update(
            &root_principal,
            item.id,
            item.revision_id,
            corlith_kernel::EntityEdit {
                title: item.title.clone(),
                published: true,
                fields,
            },
        )
        .await
        .expect("the article shows it");
    save_card(&mut owner, false, Some(&second)).await;
    assert_eq!(answer(&mut visitor, &second).await, StatusCode::OK);
    // Taken from the article: only the card's again, which is off.
    let item = ctx.entities.get_raw(item.id).await.expect("the article");
    ctx.entity_access
        .update(
            &root_principal,
            item.id,
            item.revision_id,
            corlith_kernel::EntityEdit {
                title: item.title.clone(),
                published: true,
                fields: [("cover".to_owned(), Value::Null)].into_iter().collect(),
            },
        )
        .await
        .expect("the article lets it go");
    assert_eq!(answer(&mut visitor, &second).await, StatusCode::NOT_FOUND);
}

/// BF3. An account outside the admin area uploads its portrait where its form says, with
/// `cards.edit_own` and `media.upload` and nothing less; no other door to the media library opens
/// with that, and every form offers an upload only where it would be taken.
#[corlith_db::test]
async fn bf3_a_card_upload_opens_nothing_else(db: Db) {
    let app = api_app(db).await;
    let ctx = app.context();
    let everyone = corlith_auth::AUTHENTICATED_ROLE;
    role(ctx, "uploader", &[MEDIA_UPLOAD]).await;
    role(ctx, "carded", &[cards::CARDS_EDIT_OWN]).await;
    role(ctx, "people", &["admin.access", "user.administer"]).await;
    // `cards.edit_own` by a role here, not for every account.
    let granted = ctx.roles.permissions_of(everyone).await.expect("grants");
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            everyone,
            granted
                .iter()
                .map(String::as_str)
                .filter(|permission| *permission != cards::CARDS_EDIT_OWN),
        )
        .await
        .expect("taken away");
    let count = || async {
        let list = ctx.media.files().list(None, 0, 10).await.expect("list");
        list.total
    };
    user(ctx, "both", &["uploader", "carded"]).await;
    let mut both = login(&app, "both").await;
    for path in ["/admin/media", "/admin"] {
        assert_eq!(
            both.inertia_get(path).await.status,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
    let refused = upload(&mut both, "/admin/media", 8, None).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(count().await, 0);
    let stored = file_of(&upload(&mut both, OWN_FILES, 8, None).await);
    assert_eq!(stored["visibility"], "private");
    let renditions = stored["renditions"].as_object().expect("renditions");
    assert!(!renditions.is_empty());
    for address in renditions.values() {
        let address = address.as_str().expect("an address");
        assert!(!address.contains("sig="), "nothing signed: {address}");
    }
    assert_eq!(count().await, 1);
    let show = format!("/admin/media/{}", stored["id"].as_str().expect("an id"));
    assert_eq!(
        both.inertia_get(&show).await.status,
        StatusCode::FORBIDDEN,
        "the library stays closed for one's own file, too"
    );
    // Either permission alone is not enough, and the form does not offer it.
    user(ctx, "only_card", &["carded"]).await;
    let mut only_card = login(&app, "only_card").await;
    let form = page(&mut only_card, FORM, "Admin/People/Card").await;
    assert_eq!(form.props["upload"]["allowed"], false);
    user(ctx, "only_upload", &["uploader"]).await;
    let mut only_upload = login(&app, "only_upload").await;
    for client in [&mut only_card, &mut only_upload] {
        let refused = upload(client, OWN_FILES, 9, None).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN);
    }
    // BF2: without `cards.edit_own` one's own card is neither shown, saved nor translated away.
    assert_eq!(
        only_upload.inertia_get(FORM).await.status,
        StatusCode::FORBIDDEN
    );
    let body = json!({ "title": "Mine", "published": false, "fields": {} });
    for method in [Method::PUT, Method::DELETE] {
        let answered = send(&mut only_upload, method.clone(), FORM, body.clone(), FORM).await;
        assert_eq!(answered.status, StatusCode::FORBIDDEN, "{method}");
    }
    let mut stranger = visitor(&app).await;
    let refused = upload(&mut stranger, OWN_FILES, 9, None).await;
    assert!(
        matches!(refused.status.as_u16(), 302 | 303 | 401 | 403),
        "{}",
        refused.status
    );
    assert_eq!(count().await, 1);
    // Someone else's card: the library's own address, which wants the admin area as well.
    let plain = user(ctx, "plain", &[]).await;
    let path = format!("/admin/people/{}/card", plain.id);
    for (username, roles, allowed) in [
        ("without", vec!["people"], false),
        ("with", vec!["people", "uploader"], true),
    ] {
        user(ctx, username, &roles).await;
        let mut client = login(&app, username).await;
        let form = page(&mut client, &path, "Admin/People/Card").await;
        assert_eq!(form.props["upload"]["allowed"], allowed, "{username}");
        assert_eq!(form.props["upload"]["url"], "/admin/media");
        assert_eq!(form.props["upload"]["visibility"], "private");
    }
}

/// BF1. A card takes no public file: its address would answer anyone, whatever the card says.
#[corlith_db::test]
async fn bf1_a_card_takes_no_public_file(db: Db) {
    let app = api_app(db).await;
    let ctx = app.context();
    role(ctx, "editor", &["admin.access", MEDIA_UPLOAD]).await;
    let ada = user(ctx, "ada", &["editor"]).await;
    let mut client = login(&app, "ada").await;
    let public = file_of(&upload(&mut client, "/admin/media", 8, None).await);
    assert_eq!(public["visibility"], "public");
    // A public file's renditions keep their signed addresses only.
    let signed = public["renditions"]["medium"].as_str().expect("medium");
    let (plain, _) = signed.split_once('?').expect("signed");
    assert_eq!(client.get(signed).await.status, StatusCode::OK);
    assert_eq!(client.get(plain).await.status, StatusCode::NOT_FOUND);
    let body = json!({
        "title": "Ada",
        "published": false,
        "fields": { "portrait": { "file_id": public["id"], "alt": "Ada" } },
    });
    let refused = send(&mut client, Method::PUT, FORM, body, FORM).await;
    let errors = errors_after(&mut client, &refused, FORM).await;
    assert!(
        errors["fields.portrait"]
            .as_str()
            .is_some_and(|message| message.contains("This file is public")),
        "{errors}"
    );
    assert!(cards::card_of(ctx, ada.id).await.expect("reads").is_none());
}

/// BF2. The card form of an account and the card settings are for people administrators and
/// holders of `cards.administer`, not for everyone in the admin area; ids are not told apart.
#[corlith_db::test]
async fn bf2_the_card_pages_hold_their_own_permission_checks(db: Db) {
    let app = api_app(db).await;
    let ctx = app.context();
    role(ctx, "insider", &["admin.access", "user.view"]).await;
    user(ctx, "insider", &["insider"]).await;
    let plain = user(ctx, "plain", &[]).await;
    let mut insider = login(&app, "insider").await;
    // BF11: the content pages know no list of cards.
    assert_eq!(
        insider.inertia_get("/admin/content/card").await.status,
        StatusCode::NOT_FOUND
    );
    for id in [plain.id, Uuid::now_v7()] {
        let path = format!("/admin/people/{id}/card");
        assert_eq!(
            insider.inertia_get(&path).await.status,
            StatusCode::FORBIDDEN
        );
        for method in [Method::PUT, Method::DELETE] {
            let body = json!({ "title": "Taken", "published": false, "fields": {} });
            let answered = send(&mut insider, method, &path, body, &path).await;
            assert_eq!(answered.status, StatusCode::FORBIDDEN);
        }
    }
    let settings = "/admin/people/cards";
    assert_eq!(
        insider.inertia_get(settings).await.status,
        StatusCode::FORBIDDEN
    );
    let body = json!({ "pages": "chosen", "bylines": true, "fields": {} });
    let answered = send(&mut insider, Method::PUT, settings, body, settings).await;
    assert_eq!(answered.status, StatusCode::FORBIDDEN);
    assert_eq!(
        cards::settings(ctx).await.expect("settings").pages,
        Pages::Hidden
    );
}

/// BF5. Whoever reads the people list finds the cards they may open, and an account the id of its
/// own; a token scoped to something else learns no card id, as it reads no card.
#[corlith_db::test]
async fn bf5_readers_of_a_card_find_it(db: Db) {
    let Portrait { app, ada, .. } = portrait(db).await;
    let ctx = app.context();
    portrait_audience(ctx, Audience::Administrators).await;
    role(
        ctx,
        "viewer",
        &["admin.access", "user.view", "api.tokens.own"],
    )
    .await;
    user(ctx, "viewer", &["viewer"]).await;
    let mut viewer = login(&app, "viewer").await;
    let list = page(&mut viewer, "/admin/people", "Admin/People/Index").await;
    let row = |username: &str| {
        list.props["users"]["items"]
            .as_array()
            .expect("rows")
            .iter()
            .find(|row| row["username"] == username)
            .expect("listed")
            .clone()
    };
    assert_eq!(row("viewer")["card"], Value::Null);
    let address = row("ada")["card"].as_str().expect("an address").to_owned();
    let card = cards::card_id(ctx, ada.id)
        .await
        .expect("reads")
        .expect("a card");
    assert_eq!(address, cards::page_path(card));
    let shown = page(&mut viewer, &address, "Site/Card").await;
    assert_eq!(shown.props["card"]["title"], "Ada Lovelace");
    // One's own id: to the whole account, not to a token for something else.
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            "portraits",
            [MEDIA_UPLOAD, "api.tokens.own", "content.view_published"],
        )
        .await
        .expect("grants");
    for (scopes, expected) in [
        (None, json!(card)),
        (Some(vec!["content.view_published".to_owned()]), Value::Null),
    ] {
        let token = governance::api_tokens::create(
            ctx,
            &Actor::testing_operator(),
            governance::api_tokens::NewToken {
                owner: ada.id,
                name: "test".to_owned(),
                scopes: scopes.clone(),
                expires_in_days: None,
            },
        )
        .await
        .expect("token")
        .token
        .expose()
        .to_owned();
        let me = TestClient::new(app.router())
            .send_without_xsrf(
                axum::http::Request::builder()
                    .uri("/api/v1/me")
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await;
        assert_eq!(me.status, StatusCode::OK, "{}", me.text());
        assert_eq!(me.json()["card"], expected, "{scopes:?}");
    }
}

/// BF1, the cost: one request for a public portrait reads a small, fixed number of rows by key.
#[corlith_db::test]
async fn bf1_a_portrait_costs_a_bounded_number_of_reads(db: Db) {
    let Portrait { app, file, .. } = portrait(db).await;
    let mut visitor = visitor(&app).await;
    let path = format!("/files/{file}");
    visitor.get(&path).await;
    let (answered, reads) = corlith_db::testing::count(visitor.get(&path)).await;
    assert_eq!(answered.status, StatusCode::OK);
    let ctx = app.context();
    let anonymous = ctx.access.principal_for(None).await.expect("principal");
    let record = ctx
        .media
        .files()
        .get(file.parse().expect("an id"))
        .await
        .expect("file");
    let (shown, decision) =
        corlith_db::testing::count(ctx.media.may_view(ctx, &anonymous, &record)).await;
    assert!(shown.expect("decided"));
    assert!(reads <= 20, "{reads} statements for one portrait");
    assert!(decision <= 10, "{decision} statements to decide about it");
}

/// What a holder of `media.administer` may see of every file is not what a card decides: the
/// library's readers keep seeing it (documented), nobody else does.
#[corlith_db::test]
async fn a_media_administrator_sees_every_file(db: Db) {
    let Portrait { app, file, .. } = portrait(db).await;
    let ctx = app.context();
    portrait_audience(ctx, Audience::Own).await;
    role(ctx, "librarian", &["admin.access", MEDIA_ADMINISTER]).await;
    user(ctx, "librarian", &["librarian"]).await;
    let mut librarian = login(&app, "librarian").await;
    assert_eq!(answer(&mut librarian, &file).await, StatusCode::OK);
}
