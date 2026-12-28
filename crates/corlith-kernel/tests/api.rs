//! The web API end to end, on every backend, with API tokens: what a token may do (never more
//! than its owner, never past its scope, nothing once revoked, expired, blocked or after the
//! owner's credentials changed), what a list, filter, sort or expansion reveals about items
//! the caller may not view (nothing), strict bodies, the error envelope, concurrency,
//! idempotency, CORS, rate limits, and that every route is documented and the reverse.
//!
//! Cookie access (and its CSRF check) and the admin's token page are in
//! `crates/corlith-admin/tests/api_tokens.rs`.

use std::collections::BTreeSet;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use corlith_api::operations::OPERATIONS;
use corlith_auth::{NewRole, NewUser, User, UserStatus};
use corlith_core::{HookBus, Identifier, Settings, handler_fn};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::{Cardinality, EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::governance::api_tokens::{self, NewToken};
use corlith_kernel::governance::{self, Actor, AuditQuery, audit_log};
use corlith_kernel::{App, AppBuilder, AppContext};
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

fn api_on(settings: &mut Settings) {
    settings.api.enabled = true;
}

async fn app_with(db: Db, change: impl FnOnce(&mut Settings)) -> App {
    build(AppBuilder::testing(db), change).await
}

/// [`app_with`] with the kernel's clock standing still at the present: the request budgets
/// (token buckets timed by that clock) regain nothing however slowly the test runs.
async fn still_app_with(db: Db, change: impl FnOnce(&mut Settings)) -> App {
    build(
        AppBuilder::testing(db).clock(corlith_cache::ManualClock::new(chrono::Utc::now())),
        change,
    )
    .await
}

async fn build(builder: AppBuilder, change: impl FnOnce(&mut Settings)) -> App {
    builder
        .settings(|settings| {
            api_on(settings);
            change(settings);
        })
        .build()
        .await
        .expect("builds")
}

async fn app(db: Db) -> App {
    app_with(db, |_| {}).await
}

async fn role(ctx: &AppContext, role: &str, permissions: &[&str]) {
    ctx.roles
        .create(
            &corlith_auth::testing::authorized(),
            NewRole {
                name: role.to_owned(),
                label: role.to_owned(),
                position: 0,
                is_admin: false,
            },
        )
        .await
        .expect("role");
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            role,
            permissions.iter().copied(),
        )
        .await
        .expect("grants");
}

async fn user(ctx: &AppContext, username: &str, roles: &[&str]) -> User {
    let user = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new(username, format!("{username}@example.com"), PASSWORD),
        )
        .await
        .expect("user");
    ctx.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            user.id,
            roles.iter().copied(),
        )
        .await
        .expect("roles");
    user
}

/// A token for `owner`, made by the command line.
async fn token(ctx: &AppContext, owner: Uuid, scopes: Option<&[&str]>) -> String {
    api_tokens::create(
        ctx,
        &Actor::testing_operator(),
        NewToken {
            owner,
            name: "test".to_owned(),
            scopes: scopes.map(|s| s.iter().map(|p| (*p).to_owned()).collect()),
            expires_in_days: None,
        },
    )
    .await
    .expect("token")
    .token
    .expose()
    .to_owned()
}

/// The `story` content type: formatted text, a number, a reference.
async fn story_type(ctx: &AppContext) {
    let content = name("content");
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(content, name("story"), "Story")
                .with_field(FieldDefinition::new(
                    name("body"),
                    "Body",
                    name("formatted_text"),
                ))
                .with_field(FieldDefinition::new(
                    name("rating"),
                    "Rating",
                    name("integer"),
                ))
                .with_field(
                    FieldDefinition::new(name("related"), "Related", name("entity_reference"))
                        .settings(json!({ "target_type": "content", "on_delete": "set_null" })),
                ),
        )
        .await
        .expect("subtype");
}

/// The roles every test uses: `reader` (published content), `writer` (stories: create, edit
/// and delete their own, API tokens), `editor` (stories: edit any, unpublished content).
/// Writers and editors use the administration interface (`admin.access`), which content
/// writes need through the API as in the admin (eleventh review B4).
async fn roles(ctx: &AppContext) {
    story_type(ctx).await;
    role(ctx, "reader", &["content.view_published", "api.tokens.own"]).await;
    role(
        ctx,
        "writer",
        &[
            "admin.access",
            "content.view_published",
            "content.story.create",
            "content.story.edit_own",
            "content.story.delete_own",
            "api.tokens.own",
        ],
    )
    .await;
    role(
        ctx,
        "editor",
        &[
            "admin.access",
            "content.view_published",
            "content.view_unpublished",
            "content.story.create",
            "content.story.edit_any",
            "content.story.delete_any",
            "api.tokens.own",
        ],
    )
    .await;
}

/// A story stored directly (as the site writes).
async fn story(
    ctx: &AppContext,
    owner: Option<Uuid>,
    title: &str,
    published: bool,
    fields: Value,
) -> Uuid {
    let data = EntityData {
        title: title.to_owned(),
        status: published,
        owner_id: owner,
        fields: fields.as_object().cloned().unwrap_or_default(),
        ..EntityData::default()
    };
    corlith_kernel::text::as_site(ctx.entities.create(
        NewEntity::new(name("content"), name("story"), data),
        RevisionMeta::new(owner, "Created"),
    ))
    .await
    .expect("story")
    .id
}

async fn call(
    app: &App,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Option<&Value>,
    headers: &[(&str, &str)],
) -> TestResponse {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    for (key, value) in headers {
        builder = builder.header(*key, *value);
    }
    let request = builder
        .body(match body {
            Some(body) => Body::from(body.to_string()),
            None => Body::empty(),
        })
        .expect("request");
    TestClient::new(app.router())
        .send_without_xsrf(request)
        .await
}

async fn get(app: &App, path: &str, token: Option<&str>) -> TestResponse {
    call(app, Method::GET, path, token, None, &[]).await
}

fn code(response: &TestResponse) -> String {
    serde_json::from_slice::<Value>(&response.body)
        .ok()
        .and_then(|body| body["error"]["code"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn assert_code(response: &TestResponse, status: u16, expected: &str) {
    assert_eq!(response.status.as_u16(), status, "{}", response.text());
    assert_eq!(code(response), expected, "{}", response.text());
}

// -- off by default ------------------------------------------------------------------------

#[corlith_db::test]
async fn the_api_is_off_unless_the_site_turns_it_on(db: Db) {
    let app = AppBuilder::testing(db).build().await.expect("builds");
    for path in ["/api/v1", "/api/v1/openapi.json", "/api/v1/me", "/api/nope"] {
        let response = get(&app, path, None).await;
        assert_code(&response, 404, "api_disabled");
    }
}

// -- credentials -----------------------------------------------------------------------------

#[corlith_db::test]
async fn bad_credentials_all_get_the_same_answer(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    roles(ctx).await;
    let alice = user(ctx, "alice", &["reader"]).await;
    let good = token(ctx, alice.id, None).await;
    let (prefix, _) = good.rsplit_once('_').expect("shape");
    let wrong_secret = format!("{prefix}_{}", "0".repeat(64));
    let mut answers = BTreeSet::new();
    for bad in [
        "nonsense".to_owned(),
        wrong_secret,
        format!("crlt_000000000000_{}", "a".repeat(64)),
        good.to_uppercase(),
    ] {
        let response = get(&app, "/api/v1/me", Some(&bad)).await;
        assert_code(&response, 401, "unauthenticated");
        assert!(response.header("www-authenticate").is_some());
        answers.insert(response.text());
    }
    // Another scheme, and two Authorization headers.
    let basic = call(
        &app,
        Method::GET,
        "/api/v1/me",
        None,
        None,
        &[("authorization", "Basic YTpi")],
    )
    .await;
    answers.insert(basic.text());
    let mut builder = Request::builder().uri("/api/v1/me");
    builder = builder
        .header("authorization", format!("Bearer {good}"))
        .header("authorization", format!("Bearer {good}"));
    let twice = TestClient::new(app.router())
        .send(builder.body(Body::empty()).expect("request"))
        .await;
    assert_code(&twice, 401, "unauthenticated");
    answers.insert(twice.text());
    assert_eq!(answers.len(), 1, "{answers:?}");
    // The good token works.
    let me = get(&app, "/api/v1/me", Some(&good)).await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.text());
    assert_eq!(me.json()["username"], "alice");
    assert_eq!(me.json()["credential"]["kind"], "token");
    // Anonymous: no account.
    assert_code(&get(&app, "/api/v1/me", None).await, 401, "unauthenticated");
}

#[corlith_db::test]
async fn tokens_are_stored_only_as_keyed_digests(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    roles(ctx).await;
    let alice = user(ctx, "alice", &["reader"]).await;
    let text = token(ctx, alice.id, None).await;
    let secret = text.rsplit_once('_').expect("shape").1;
    let rows: Vec<(String, String)> = db
        .fetch_all(
            &Query::select()
                .columns(["prefix", "digest"])
                .from("api_tokens")
                .to_owned(),
        )
        .await
        .expect("rows");
    assert_eq!(rows.len(), 1);
    let (prefix, digest) = &rows[0];
    assert!(text.contains(prefix.as_str()));
    assert_ne!(digest, secret);
    assert!(!digest.contains(secret) && !text.contains(digest.as_str()));
    // The digest is keyed: the plain SHA-256 of the secret is not it.
    use sha2::Digest;
    let plain = hex::encode(sha2::Sha256::digest(hex::decode(secret).expect("hex")));
    assert_ne!(&plain, digest);
    // Writes of the token table through the modules' handle are refused.
    let write = ctx
        .db
        .execute(
            &Query::update()
                .table("api_tokens")
                .value("revoked_at", Option::<corlith_db::Timestamp>::None)
                .to_owned(),
        )
        .await;
    assert!(
        write.is_err(),
        "the guarded handle must refuse api_tokens writes"
    );
}

#[corlith_db::test]
async fn a_token_never_exceeds_its_owner_and_role_changes_apply_at_once(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    roles(ctx).await;
    let wanda = user(ctx, "wanda", &["writer"]).await;
    // A scope naming what the owner does not hold is refused when the token is made.
    let refused = api_tokens::create(
        ctx,
        &Actor::testing_operator(),
        NewToken {
            owner: wanda.id,
            name: "too much".into(),
            scopes: Some(vec!["content.view_unpublished".into()]),
            expires_in_days: None,
        },
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    let text = token(ctx, wanda.id, None).await;
    let created = call(
        &app,
        Method::POST,
        "/api/v1/types/story/items",
        Some(&text),
        Some(&json!({ "title": "Mine", "published": false })),
        &[],
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    // Pages are not hers to create.
    let page = call(
        &app,
        Method::POST,
        "/api/v1/types/page/items",
        Some(&text),
        Some(&json!({ "title": "Nope" })),
        &[],
    )
    .await;
    assert_code(&page, 403, "forbidden");
    // The role loses `create`: the very next request is refused.
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            "writer",
            [
                "content.view_published",
                "content.story.edit_own",
                "api.tokens.own",
            ],
        )
        .await
        .expect("grants");
    let again = call(
        &app,
        Method::POST,
        "/api/v1/types/story/items",
        Some(&text),
        Some(&json!({ "title": "Again" })),
        &[],
    )
    .await;
    assert_code(&again, 403, "forbidden");
}

#[corlith_db::test]
async fn an_administrators_token_is_not_an_administrator(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    roles(ctx).await;
    let root = user(ctx, "root", &["administrator"]).await;
    let alice = user(ctx, "alice", &["writer"]).await;
    let hidden = story(ctx, Some(alice.id), "Draft", false, json!({})).await;
    let full = token(ctx, root.id, None).await;
    let me = get(&app, "/api/v1/me", Some(&full)).await.json();
    let permissions: BTreeSet<String> = me["permissions"]
        .as_array()
        .expect("list")
        .iter()
        .filter_map(|p| p.as_str().map(str::to_owned))
        .collect();
    assert!(permissions.contains("content.view_unpublished"));
    // Unscoped: every declared permission, so the draft is visible.
    let seen = get(
        &app,
        &format!("/api/v1/types/story/items/{hidden}"),
        Some(&full),
    )
    .await;
    assert_eq!(seen.status, StatusCode::OK, "{}", seen.text());
    // Scoped to reading published content: nothing more, although the owner is an admin.
    let narrow = token(ctx, root.id, Some(&["content.view_published"])).await;
    let me = get(&app, "/api/v1/me", Some(&narrow)).await.json();
    assert_eq!(me["permissions"], json!(["content.view_published"]));
    assert_code(
        &get(
            &app,
            &format!("/api/v1/types/story/items/{hidden}"),
            Some(&narrow),
        )
        .await,
        404,
        "not_found",
    );
    let create = call(
        &app,
        Method::POST,
        "/api/v1/types/story/items",
        Some(&narrow),
        Some(&json!({ "title": "x" })),
        &[],
    )
    .await;
    assert_code(&create, 403, "forbidden");
    // No route of the API makes tokens (a token cannot mint tokens).
    let mint = call(
        &app,
        Method::POST,
        "/api/v1/tokens",
        Some(&full),
        Some(&json!({ "name": "x" })),
        &[],
    )
    .await;
    assert_code(&mint, 404, "route_not_found");
}

#[corlith_db::test]
async fn revoked_expired_and_blocked_tokens_stop_at_once(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    roles(ctx).await;
    let alice = user(ctx, "alice", &["reader"]).await;
    let bob = user(ctx, "bob", &["reader"]).await;
    let carol = user(ctx, "carol", &["reader"]).await;

    // Revoked (by the owner through the API itself).
    let revoked = token(ctx, alice.id, None).await;
    assert_eq!(
        get(&app, "/api/v1/me", Some(&revoked)).await.status,
        StatusCode::OK
    );
    let gone = call(
        &app,
        Method::DELETE,
        "/api/v1/tokens/current",
        Some(&revoked),
        None,
        &[],
    )
    .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text());
    assert_code(
        &get(&app, "/api/v1/me", Some(&revoked)).await,
        401,
        "unauthenticated",
    );

    // Expired.
    let expired = token(ctx, alice.id, None).await;
    let prefix = expired.split('_').nth(1).expect("prefix").to_owned();
    db.execute(
        &Query::update()
            .table("api_tokens")
            .value(
                "expires_at",
                corlith_db::Timestamp::from_datetime(
                    chrono::Utc::now() - chrono::TimeDelta::seconds(1),
                )
                .expect("time"),
            )
            .and_where(Expr::col("prefix").eq(prefix))
            .to_owned(),
    )
    .await
    .expect("expire");
    assert_code(
        &get(&app, "/api/v1/me", Some(&expired)).await,
        401,
        "unauthenticated",
    );

    // Blocked owner; unblocking does not bring the token back (its credentials changed).
    let blocked = token(ctx, bob.id, None).await;
    governance::set_user_status(ctx, &Actor::testing_operator(), bob.id, UserStatus::Blocked)
        .await
        .expect("block");
    assert_code(
        &get(&app, "/api/v1/me", Some(&blocked)).await,
        401,
        "unauthenticated",
    );
    governance::set_user_status(ctx, &Actor::testing_operator(), bob.id, UserStatus::Active)
        .await
        .expect("unblock");
    assert_code(
        &get(&app, "/api/v1/me", Some(&blocked)).await,
        401,
        "unauthenticated",
    );

    // A new password ends the owner's tokens as it ends their sessions.
    let carols = token(ctx, carol.id, None).await;
    assert_eq!(
        get(&app, "/api/v1/me", Some(&carols)).await.status,
        StatusCode::OK
    );
    governance::set_password(
        ctx,
        &Actor::testing_operator(),
        carol.id,
        "another long passphrase 42",
    )
    .await
    .expect("password");
    assert_code(
        &get(&app, "/api/v1/me", Some(&carols)).await,
        401,
        "unauthenticated",
    );

    // Revoking from the API needs a token request.
    assert_code(
        &call(
            &app,
            Method::DELETE,
            "/api/v1/tokens/current",
            None,
            None,
            &[],
        )
        .await,
        401,
        "unauthenticated",
    );
}

#[corlith_db::test]
async fn making_and_revoking_tokens_follows_the_gate_and_is_audited(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    roles(ctx).await;
    role(ctx, "nobody", &["content.view_published"]).await;
    let alice = user(ctx, "alice", &["reader"]).await;
    let bob = user(ctx, "bob", &["reader"]).await;
    let nemo = user(ctx, "nemo", &["nobody"]).await;
    let new = |owner: Uuid| NewToken {
        owner,
        name: "x".into(),
        scopes: None,
        expires_in_days: Some(30),
    };
    // For oneself with `api.tokens.own`; not without it; never for someone else.
    let own = api_tokens::create(ctx, &Actor::unattended(alice.id), new(alice.id))
        .await
        .expect("own token");
    assert!(
        api_tokens::create(ctx, &Actor::unattended(nemo.id), new(nemo.id))
            .await
            .is_err()
    );
    let theirs = api_tokens::create(ctx, &Actor::unattended(alice.id), new(bob.id)).await;
    assert!(
        theirs
            .as_ref()
            .is_err_and(|e| e.to_string().contains("another account")),
        "{theirs:?}"
    );
    // Lifetimes are bounded.
    let forever = api_tokens::create(
        ctx,
        &Actor::testing_operator(),
        NewToken {
            expires_in_days: Some(10_000),
            ..new(bob.id)
        },
    )
    .await;
    assert!(forever.is_err());
    // Someone else cannot revoke it (it does not exist for them); the owner can.
    let foreign = api_tokens::revoke(ctx, &Actor::unattended(bob.id), own.record.id).await;
    assert!(
        matches!(foreign, Err(corlith_core::Error::NotFound(_))),
        "{foreign:?}"
    );
    api_tokens::revoke(ctx, &Actor::unattended(alice.id), own.record.id)
        .await
        .expect("revoked");
    let records = audit_log(
        ctx,
        &AuditQuery {
            action: Some("api.token.".into()),
            limit: 20,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit");
    let actions: Vec<&str> = records.entries.iter().map(|e| e.action.as_str()).collect();
    assert_eq!(
        actions,
        ["api.token.revoke", "api.token.create"],
        "{actions:?}"
    );
    let text = serde_json::to_string(&records.entries).expect("json");
    assert!(
        !text.contains(own.token.expose()),
        "the secret is never audited"
    );
}

// -- what a caller may see ---------------------------------------------------------------------

#[corlith_db::test]
async fn lists_filters_sorts_and_expansions_reveal_nothing_hidden(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    roles(ctx).await;
    let reader = user(ctx, "reader1", &["reader"]).await;
    let other = user(ctx, "other", &["writer"]).await;
    let secret = story(
        ctx,
        Some(other.id),
        "Secret merger",
        false,
        json!({ "rating": 42, "body": { "value": "classified", "format": "plain" } }),
    )
    .await;
    let public = story(
        ctx,
        Some(other.id),
        "Public note",
        true,
        json!({ "rating": 1, "related": secret.to_string() }),
    )
    .await;
    let dangling = story(ctx, None, "Dangling", true, json!({ "rating": 2 })).await;
    let text = token(ctx, reader.id, None).await;
    let list = |query: &str| format!("/api/v1/types/story/items{query}");

    let all = get(&app, &list(""), Some(&text)).await.json();
    assert_eq!(all["total"], 2, "{all}");
    for probe in [
        "?where.title.contains=Secret",
        "?where.rating.eq=42",
        "?where.rating.gte=40",
        "?where.published.eq=false",
        "?where.rating.in=42,43",
    ] {
        let page = get(&app, &list(probe), Some(&text)).await;
        assert_eq!(page.status, StatusCode::OK, "{probe}: {}", page.text());
        assert_eq!(page.json()["total"], 0, "{probe}: {}", page.text());
        assert_eq!(page.json()["items"], json!([]), "{probe}");
    }
    // Sorting by a value only hidden items have changes nothing visible.
    let sorted = get(&app, &list("?order=rating:desc"), Some(&text))
        .await
        .json();
    assert_eq!(sorted["total"], 2);
    let ids: Vec<&str> = sorted["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|item| item["id"].as_str())
        .collect();
    assert!(!ids.contains(&secret.to_string().as_str()));
    // Formatted text cannot be probed: filtering on it is refused for everyone.
    assert_code(
        &get(&app, &list("?where.body.contains=classified"), Some(&text)).await,
        400,
        "invalid_query",
    );
    // A hidden item answers exactly as a missing one.
    let hidden = get(&app, &list(&format!("/{secret}")), Some(&text)).await;
    let missing = get(&app, &list(&format!("/{}", Uuid::now_v7())), Some(&text)).await;
    assert_code(&hidden, 404, "not_found");
    assert_eq!(hidden.text(), missing.text());
    // Expanding a reference to it shows nothing, like a reference to nothing.
    let expanded = get(
        &app,
        &list(&format!("/{public}?expand=related")),
        Some(&text),
    )
    .await;
    assert_eq!(expanded.status, StatusCode::OK, "{}", expanded.text());
    assert_eq!(expanded.json()["expanded"], json!({}));
    let listed = get(&app, &list("?expand=related"), Some(&text))
        .await
        .json();
    assert_eq!(listed["expanded"], json!({}), "{listed}");
    let _ = dangling;
    // Changing or reading the history of a hidden item: not found, never forbidden.
    let writer_token = token(ctx, user(ctx, "writer2", &["writer"]).await.id, None).await;
    for (method, path) in [
        (Method::PATCH, list(&format!("/{secret}"))),
        (Method::DELETE, list(&format!("/{secret}"))),
        (Method::GET, list(&format!("/{secret}/revisions"))),
    ] {
        let response = call(
            &app,
            method.clone(),
            &path,
            Some(&writer_token),
            (method == Method::PATCH).then_some(&json!({ "title": "x" })),
            &[("if-match", "\"00000000000000000000000000000000\"")],
        )
        .await;
        assert_code(&response, 404, "not_found");
    }
    // A visible item the caller may not change: forbidden (they know it exists).
    let response = call(
        &app,
        Method::PATCH,
        &list(&format!("/{public}")),
        Some(&writer_token),
        Some(&json!({ "title": "x" })),
        &[("if-match", "\"00000000000000000000000000000000\"")],
    )
    .await;
    assert_code(&response, 403, "forbidden");
    // Accounts: someone else's is not found without `user.view`, like a missing one.
    let foreign = get(&app, &format!("/api/v1/users/{}", other.id), Some(&text)).await;
    let nobody = get(
        &app,
        &format!("/api/v1/users/{}", Uuid::now_v7()),
        Some(&text),
    )
    .await;
    assert_code(&foreign, 404, "not_found");
    assert_eq!(foreign.text(), nobody.text());
    assert_code(
        &get(&app, "/api/v1/users", Some(&text)).await,
        403,
        "forbidden",
    );
    let own = get(&app, &format!("/api/v1/users/{}", reader.id), Some(&text)).await;
    assert_eq!(own.status, StatusCode::OK);
    // A content type the caller has no permission on is not found (signed-in accounts read
    // published content by default; take that away here).
    let kept: Vec<String> = ctx
        .roles
        .permissions_of("authenticated")
        .await
        .expect("grants")
        .into_iter()
        .filter(|permission| permission != "content.view_published")
        .collect();
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            "authenticated",
            kept.iter().map(String::as_str),
        )
        .await
        .expect("grants");
    role(ctx, "outsider", &["api.tokens.own"]).await;
    let outsider = token(ctx, user(ctx, "outsider", &["outsider"]).await.id, None).await;
    assert_code(
        &get(&app, "/api/v1/types/story", Some(&outsider)).await,
        404,
        "not_found",
    );
    assert_eq!(
        get(&app, "/api/v1/types", Some(&outsider)).await.json()["items"],
        json!([])
    );
}

#[corlith_db::test]
async fn formatted_text_sources_go_only_to_those_who_may_edit(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    roles(ctx).await;
    let writer = user(ctx, "writer1", &["writer"]).await;
    let reader = user(ctx, "reader1", &["reader"]).await;
    let id = story(
        ctx,
        Some(writer.id),
        "With body",
        true,
        json!({ "body": { "value": "<p>Hello</p><!-- internal note -->", "format": "basic" } }),
    )
    .await;
    let path = format!("/api/v1/types/story/items/{id}");
    let as_reader = get(&app, &path, Some(&token(ctx, reader.id, None).await)).await;
    assert_eq!(as_reader.status, StatusCode::OK, "{}", as_reader.text());
    let body = &as_reader.json()["item"]["fields"]["body"];
    assert!(body.get("value").is_none(), "{body}");
    assert!(!as_reader.text().contains("internal note"));
    assert!(
        body["rendered"]["safe_html"]
            .as_str()
            .is_some_and(|html| html.contains("Hello"))
    );
    assert_eq!(as_reader.json()["item"]["editable"], false);
    let as_writer = get(&app, &path, Some(&token(ctx, writer.id, None).await))
        .await
        .json();
    assert_eq!(
        as_writer["item"]["fields"]["body"]["value"],
        "<p>Hello</p><!-- internal note -->"
    );
    assert_eq!(as_writer["item"]["editable"], true);
}

// -- writes ---------------------------------------------------------------------------------

#[corlith_db::test]
async fn protected_members_cannot_be_assigned(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    roles(ctx).await;
    let writer = user(ctx, "writer1", &["writer"]).await;
    let victim = user(ctx, "victim", &["writer"]).await;
    let text = token(ctx, writer.id, None).await;
    for body in [
        json!({ "title": "x", "owner_id": victim.id }),
        json!({ "title": "x", "owner": "victim" }),
        json!({ "title": "x", "status": true }),
        json!({ "title": "x", "revision_id": Uuid::now_v7() }),
        json!({ "title": "x", "created_at": "2000-01-01T00:00:00Z" }),
        json!({ "title": "x", "id": Uuid::now_v7() }),
        json!({ "title": "x", "type": "page" }),
        json!({ "title": "x", "fields": { "no_such_field": 1 } }),
    ] {
        let response = call(
            &app,
            Method::POST,
            "/api/v1/types/story/items",
            Some(&text),
            Some(&body),
            &[],
        )
        .await;
        assert!(
            matches!(
                code(&response).as_str(),
                "invalid_body" | "validation_failed"
            ),
            "{body}: {}",
            response.text()
        );
    }
    let created = call(
        &app,
        Method::POST,
        "/api/v1/types/story/items",
        Some(&text),
        Some(&json!({ "title": "Mine" })),
        &[],
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    let item = &created.json()["item"];
    // The owner is named by username only to callers who may see the people list; anyone
    // else gets the author's byline, and the site shows none by default (account cards).
    assert_eq!(item["owner"], Value::Null);
    let id = item["id"].as_str().expect("id").to_owned();
    let stored = ctx
        .entities
        .get_raw(Uuid::parse_str(&id).expect("uuid"))
        .await
        .expect("stored");
    assert_eq!(stored.owner_id, Some(writer.id));
    let etag = created.header("etag").expect("etag").to_owned();
    for body in [
        json!({ "owner_id": victim.id }),
        json!({ "revision": Uuid::now_v7() }),
        json!({ "status": false }),
    ] {
        let response = call(
            &app,
            Method::PATCH,
            &format!("/api/v1/types/story/items/{id}"),
            Some(&text),
            Some(&body),
            &[("if-match", &etag)],
        )
        .await;
        assert_code(&response, 400, "invalid_body");
    }
    assert_eq!(
        ctx.entities
            .get_raw(stored.id)
            .await
            .expect("stored")
            .owner_id,
        Some(writer.id)
    );
}

#[corlith_db::test]
async fn updates_need_the_current_revision(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    roles(ctx).await;
    let writer = user(ctx, "writer1", &["writer"]).await;
    let text = token(ctx, writer.id, None).await;
    let created = call(
        &app,
        Method::POST,
        "/api/v1/types/story/items",
        Some(&text),
        Some(&json!({ "title": "One", "fields": { "rating": 1 } })),
        &[],
    )
    .await;
    let id = created.json()["item"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let first = created.header("etag").expect("etag").to_owned();
    let path = format!("/api/v1/types/story/items/{id}");
    let read = get(&app, &path, Some(&text)).await;
    assert_eq!(read.header("etag"), Some(first.as_str()));
    let body = json!({ "title": "Two" });
    assert_code(
        &call(&app, Method::PATCH, &path, Some(&text), Some(&body), &[]).await,
        428,
        "precondition_required",
    );
    let updated = call(
        &app,
        Method::PATCH,
        &path,
        Some(&text),
        Some(&body),
        &[("if-match", &first)],
    )
    .await;
    assert_eq!(updated.status, StatusCode::OK, "{}", updated.text());
    assert_eq!(updated.json()["item"]["title"], "Two");
    assert_eq!(
        updated.json()["item"]["fields"]["rating"],
        1,
        "untouched fields are kept"
    );
    let second = updated.header("etag").expect("etag").to_owned();
    assert_ne!(first, second);
    // The old tag is stale now.
    assert_code(
        &call(
            &app,
            Method::PATCH,
            &path,
            Some(&text),
            Some(&json!({ "title": "Three" })),
            &[("if-match", &first)],
        )
        .await,
        412,
        "precondition_failed",
    );
    assert_code(
        &call(
            &app,
            Method::PATCH,
            &path,
            Some(&text),
            Some(&json!({ "title": "Three" })),
            &[("if-match", "*")],
        )
        .await,
        412,
        "precondition_failed",
    );
    // A field set to null is emptied.
    let cleared = call(
        &app,
        Method::PATCH,
        &path,
        Some(&text),
        Some(&json!({ "fields": { "rating": null } })),
        &[("if-match", &second)],
    )
    .await;
    assert_eq!(cleared.status, StatusCode::OK, "{}", cleared.text());
    assert!(cleared.json()["item"]["fields"].get("rating").is_none());
    // Revisions, as the admin shows them.
    let revisions = get(&app, &format!("{path}/revisions"), Some(&text))
        .await
        .json();
    assert_eq!(
        revisions["items"].as_array().map(Vec::len),
        Some(3),
        "{revisions}"
    );
    let oldest = revisions["items"][2]["id"].as_str().expect("id").to_owned();
    let revision = get(&app, &format!("{path}/revisions/{oldest}"), Some(&text))
        .await
        .json();
    assert_eq!(revision["title"], "One");
    // Delete with a stale tag: refused; with none: done.
    let current = get(&app, &path, Some(&text))
        .await
        .header("etag")
        .expect("etag")
        .to_owned();
    assert_code(
        &call(
            &app,
            Method::DELETE,
            &path,
            Some(&text),
            None,
            &[("if-match", &first)],
        )
        .await,
        412,
        "precondition_failed",
    );
    let deleted = call(
        &app,
        Method::DELETE,
        &path,
        Some(&text),
        None,
        &[("if-match", &current)],
    )
    .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.text());
    assert_code(&get(&app, &path, Some(&text)).await, 404, "not_found");
}

#[corlith_db::test]
async fn writes_run_the_save_pipeline_and_its_hooks(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    roles(ctx).await;
    ctx.hooks.register(
        "entity.content.story.before_save",
        "test",
        HookBus::DEFAULT_PRIORITY,
        handler_fn(|mut payload: Value| async move {
            if let Some(title) = payload["title"].as_str() {
                payload["title"] = json!(format!("{title} (checked)"));
            }
            Ok(payload)
        }),
    );
    let writer = user(ctx, "writer1", &["writer"]).await;
    let text = token(ctx, writer.id, None).await;
    let created = call(
        &app,
        Method::POST,
        "/api/v1/types/story/items",
        Some(&text),
        Some(&json!({ "title": "Hooked", "fields": { "rating": "not a number" } })),
        &[],
    )
    .await;
    assert_code(&created, 422, "validation_failed");
    assert!(
        created.json()["error"]["fields"]["fields.rating"].is_array(),
        "{}",
        created.text()
    );
    let created = call(
        &app,
        Method::POST,
        "/api/v1/types/story/items",
        Some(&text),
        Some(&json!({ "title": "Hooked", "fields": { "body": { "value": "<b>x</b>", "format": "basic" } } })),
        &[],
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    assert_eq!(
        created.json()["item"]["title"],
        "Hooked (checked)",
        "{}",
        created.text()
    );
    // A format the author may not use is refused, as in the content form.
    let rich = call(
        &app,
        Method::POST,
        "/api/v1/types/story/items",
        Some(&text),
        Some(&json!({ "title": "Rich", "fields": { "body": { "value": "<b>x</b>", "format": "rich" } } })),
        &[],
    )
    .await;
    assert_code(&rich, 422, "validation_failed");
}

#[corlith_db::test]
async fn bodies_are_bounded_strict_and_json(db: Db) {
    let app = app_with(db, |settings| settings.api.max_body_bytes = 2048).await;
    let ctx = app.context();
    roles(ctx).await;
    let writer = user(ctx, "writer1", &["writer"]).await;
    let text = token(ctx, writer.id, None).await;
    let path = "/api/v1/types/story/items";
    let big = json!({ "title": "x".repeat(4096) });
    assert_code(
        &call(&app, Method::POST, path, Some(&text), Some(&big), &[]).await,
        413,
        "payload_too_large",
    );
    let deep = format!(
        r#"{{"title": "x", "fields": {{"meta": {}1{}}}}}"#,
        "[".repeat(100),
        "]".repeat(100)
    );
    let response = TestClient::new(app.router())
        .send_without_xsrf(
            Request::post(path)
                .header("authorization", format!("Bearer {text}"))
                .header("content-type", "application/json")
                .body(Body::from(deep))
                .expect("request"),
        )
        .await;
    assert_code(&response, 400, "invalid_body");
    let form = TestClient::new(app.router())
        .send_without_xsrf(
            Request::post(path)
                .header("authorization", format!("Bearer {text}"))
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from("title=x"))
                .expect("request"),
        )
        .await;
    assert_code(&form, 415, "unsupported_media_type");
    let not_json = TestClient::new(app.router())
        .send_without_xsrf(
            Request::post(path)
                .header("authorization", format!("Bearer {text}"))
                .header("content-type", "application/json")
                .body(Body::from("{\"title\": "))
                .expect("request"),
        )
        .await;
    assert_code(&not_json, 400, "invalid_body");
    let get_with_body = TestClient::new(app.router())
        .send_without_xsrf(
            Request::get("/api/v1/me")
                .header("authorization", format!("Bearer {text}"))
                .body(Body::from("{}"))
                .expect("request"),
        )
        .await;
    assert_code(&get_with_body, 400, "invalid_body");
}

#[corlith_db::test]
async fn query_parameters_cannot_inject_or_overreach(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    roles(ctx).await;
    let reader = user(ctx, "reader1", &["reader"]).await;
    story(ctx, None, "Kept", true, json!({ "rating": 5 })).await;
    let text = token(ctx, reader.id, None).await;
    let evil = "x%27);%20DROP%20TABLE%20entities;%20--";
    let page = get(
        &app,
        &format!("/api/v1/types/story/items?where.title.contains={evil}"),
        Some(&text),
    )
    .await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.text());
    assert_eq!(page.json()["total"], 0);
    let still = get(&app, "/api/v1/types/story/items", Some(&text))
        .await
        .json();
    assert_eq!(still["total"], 1, "the table is intact");
    for bad in [
        "where.title%27--.eq=1",
        "where.rating.eq=1%20OR%201=1",
        "order=title;DROP",
        "order=rating:asc%20--",
        "select=title,%22fields%22",
        "limit=1000",
        "limit=-1",
        "page=2",
        "where.rating.gt=1&where.rating.gt=2",
        "cursor=c1.eyJvIjo5OTk5OTk5LCJmIjoiIn0",
    ] {
        let response = get(
            &app,
            &format!("/api/v1/types/story/items?{bad}"),
            Some(&text),
        )
        .await;
        assert!(
            matches!(code(&response).as_str(), "invalid_query" | "invalid_cursor"),
            "{bad}: {}",
            response.text()
        );
    }
}

#[corlith_db::test]
async fn lists_page_with_cursors_bound_to_their_query(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    roles(ctx).await;
    let reader = user(ctx, "reader1", &["reader"]).await;
    for index in 0..5 {
        story(
            ctx,
            None,
            &format!("Item {index}"),
            true,
            json!({ "rating": index }),
        )
        .await;
    }
    let text = token(ctx, reader.id, None).await;
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let path = match &cursor {
            Some(cursor) => {
                format!("/api/v1/types/story/items?order=rating:asc&limit=2&cursor={cursor}")
            }
            None => "/api/v1/types/story/items?order=rating:asc&limit=2".to_owned(),
        };
        let page = get(&app, &path, Some(&text)).await.json();
        assert_eq!(page["total"], 5);
        for item in page["items"].as_array().expect("items") {
            seen.push(item["fields"]["rating"].as_i64().expect("rating"));
        }
        match page["next_cursor"].as_str() {
            Some(next) => cursor = Some(next.to_owned()),
            None => break,
        }
    }
    assert_eq!(seen, [0, 1, 2, 3, 4]);
    // The first page's cursor does not fit another query.
    let first = get(
        &app,
        "/api/v1/types/story/items?order=rating:asc&limit=2",
        Some(&text),
    )
    .await
    .json();
    let next = first["next_cursor"].as_str().expect("cursor");
    let other = get(
        &app,
        &format!("/api/v1/types/story/items?order=title:asc&cursor={next}"),
        Some(&text),
    )
    .await;
    assert_code(&other, 400, "invalid_cursor");
    // Sparse members.
    let sparse = get(
        &app,
        "/api/v1/types/story/items?select=title&limit=1",
        Some(&text),
    )
    .await
    .json();
    let keys: BTreeSet<&str> = sparse["items"][0]
        .as_object()
        .expect("item")
        .keys()
        .map(String::as_str)
        .collect();
    // The item's identity and its languages always come.
    assert_eq!(
        keys,
        BTreeSet::from([
            "editable",
            "id",
            "language",
            "languages",
            "revision",
            "title",
            "translation",
            "type"
        ])
    );
}

#[corlith_db::test]
async fn creates_with_an_idempotency_key_happen_once(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    roles(ctx).await;
    let writer = user(ctx, "writer1", &["writer"]).await;
    let text = token(ctx, writer.id, None).await;
    let body = json!({ "title": "Once" });
    let key = [("idempotency-key", "order-42")];
    let first = call(
        &app,
        Method::POST,
        "/api/v1/types/story/items",
        Some(&text),
        Some(&body),
        &key,
    )
    .await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.text());
    let again = call(
        &app,
        Method::POST,
        "/api/v1/types/story/items",
        Some(&text),
        Some(&body),
        &key,
    )
    .await;
    assert_eq!(again.status, StatusCode::CREATED, "{}", again.text());
    assert_eq!(again.json()["item"]["id"], first.json()["item"]["id"]);
    assert_eq!(again.header("idempotent-replayed"), Some("true"));
    let other = call(
        &app,
        Method::POST,
        "/api/v1/types/story/items",
        Some(&text),
        Some(&json!({ "title": "Twice" })),
        &key,
    )
    .await;
    assert_code(&other, 422, "idempotency_mismatch");
    let bad = call(
        &app,
        Method::POST,
        "/api/v1/types/story/items",
        Some(&text),
        Some(&body),
        &[("idempotency-key", "no spaces allowed")],
    )
    .await;
    assert_code(&bad, 422, "validation_failed");
    let list = get(&app, "/api/v1/types/story/items", Some(&text))
        .await
        .json();
    assert_eq!(list["total"], 1, "{list}");
}

// -- the HTTP surface ---------------------------------------------------------------------------

#[corlith_db::test]
async fn cors_is_off_by_default_and_never_with_credentials(db: Db) {
    let closed = app(db.clone()).await;
    let response = call(
        &closed,
        Method::GET,
        "/api/v1",
        None,
        None,
        &[("origin", "https://app.example.org")],
    )
    .await;
    assert_eq!(response.status, StatusCode::OK);
    assert!(response.header("access-control-allow-origin").is_none());
    drop(closed);
    let open = app_with(db, |settings| {
        settings.api.cors_origins = vec!["https://app.example.org".into()];
    })
    .await;
    let allowed = call(
        &open,
        Method::GET,
        "/api/v1",
        None,
        None,
        &[("origin", "https://app.example.org")],
    )
    .await;
    assert_eq!(
        allowed.header("access-control-allow-origin"),
        Some("https://app.example.org")
    );
    assert!(allowed.header("access-control-allow-credentials").is_none());
    assert!(
        allowed
            .header("vary")
            .is_some_and(|vary| vary.contains("Origin"))
    );
    let other = call(
        &open,
        Method::GET,
        "/api/v1",
        None,
        None,
        &[("origin", "https://evil.example")],
    )
    .await;
    assert!(other.header("access-control-allow-origin").is_none());
    let preflight = call(
        &open,
        Method::OPTIONS,
        "/api/v1/types/story/items",
        None,
        None,
        &[
            ("origin", "https://app.example.org"),
            ("access-control-request-method", "POST"),
        ],
    )
    .await;
    assert_eq!(preflight.status, StatusCode::NO_CONTENT);
    assert!(
        preflight
            .header("access-control-allow-methods")
            .is_some_and(|m| m.contains("PATCH"))
    );
    assert!(
        preflight
            .header("access-control-allow-credentials")
            .is_none()
    );
}

#[corlith_db::test]
async fn responses_are_never_stored_and_rate_limits_apply(db: Db) {
    let app = still_app_with(db, |settings| settings.api.requests_per_minute = 3).await;
    let ctx = app.context();
    roles(ctx).await;
    let reader = user(ctx, "reader1", &["reader"]).await;
    let text = token(ctx, reader.id, None).await;
    for _ in 0..3 {
        let response = get(&app, "/api/v1/me", Some(&text)).await;
        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(response.header("cache-control"), Some("no-store"));
    }
    let limited = get(&app, "/api/v1/me", Some(&text)).await;
    assert_code(&limited, 429, "rate_limited");
    assert!(limited.header("retry-after").is_some());
    // Another credential has its own budget.
    let other = token(ctx, user(ctx, "reader2", &["reader"]).await.id, None).await;
    assert_eq!(
        get(&app, "/api/v1/me", Some(&other)).await.status,
        StatusCode::OK
    );
}

#[corlith_db::test]
async fn client_budget_applies_before_credentials(db: Db) {
    let app = still_app_with(db, |settings| settings.api.client_requests_per_minute = 2).await;
    for _ in 0..2 {
        assert_eq!(
            get(&app, "/api/v1", Some("garbage")).await.status,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_code(&get(&app, "/api/v1", None).await, 429, "rate_limited");
}

/// A value for each path capture of an operation.
fn fill(path: &str) -> String {
    path.replace("{type}", "story")
        .replace("{id}", &Uuid::now_v7().to_string())
        .replace("{revision}", &Uuid::now_v7().to_string())
        .replace("{name}", "main")
}

#[corlith_db::test]
async fn every_route_is_documented_and_every_documented_route_answers(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    roles(ctx).await;
    let writer = user(ctx, "writer1", &["writer"]).await;
    let text = token(ctx, writer.id, None).await;
    let doc = get(&app, "/api/v1/openapi.json", None).await;
    assert_eq!(doc.status, StatusCode::OK);
    assert_eq!(doc.header("cache-control"), Some("public, max-age=300"));
    let doc = doc.json();
    let mut documented = BTreeSet::new();
    for (path, item) in doc["paths"].as_object().expect("paths") {
        for method in item.as_object().expect("item").keys() {
            documented.insert((method.to_uppercase(), path.clone()));
        }
    }
    let mut table: BTreeSet<(String, String)> = OPERATIONS
        .iter()
        .map(|op| (op.method.as_str().to_owned(), op.path.to_owned()))
        .collect();
    // The tools' routes, described from their own definitions (ARCHITECTURE "Tools").
    let tools: Vec<String> = corlith_kernel::tools::registry()
        .expect("the tools")
        .described()
        .iter()
        .filter(|d| d.definition.on(corlith_kernel::tools::Front::Api))
        .map(|d| corlith_tools::openapi::tool_path(d.definition.name))
        .collect();
    table.insert((
        "GET".to_owned(),
        corlith_tools::openapi::TOOLS_PATH.to_owned(),
    ));
    table.insert((
        "POST".to_owned(),
        corlith_tools::openapi::AGENT_PATH.to_owned(),
    ));
    table.extend(tools.iter().map(|path| ("POST".to_owned(), path.clone())));
    assert_eq!(documented, table);
    for path in &tools {
        let response = call(&app, Method::POST, path, Some(&text), Some(&json!({})), &[]).await;
        assert_ne!(code(&response), "route_not_found", "POST {path}");
        let response = call(&app, Method::GET, path, Some(&text), None, &[]).await;
        assert_code(&response, 404, "route_not_found");
    }
    // Each documented route is routed (whatever it answers, it is not "no such route")…
    for op in OPERATIONS {
        let method = Method::from_bytes(op.method.as_str().as_bytes()).expect("method");
        let body = op.request.map(|_| json!({}));
        // A fresh token each time: one operation revokes the token it is called with.
        let fresh = token(ctx, writer.id, None).await;
        let response = call(
            &app,
            method,
            &fill(op.path),
            Some(&fresh),
            body.as_ref(),
            &[],
        )
        .await;
        assert_ne!(
            code(&response),
            "route_not_found",
            "{} {}",
            op.method.as_str(),
            op.path
        );
    }
    // …and nothing else under /api is.
    for (method, path) in [
        (Method::GET, "/api"),
        (Method::GET, "/api/v2"),
        (Method::GET, "/api/v1/nope"),
        (
            Method::PUT,
            "/api/v1/types/story/items/00000000-0000-0000-0000-000000000000",
        ),
        (Method::POST, "/api/v1/me"),
        (Method::GET, "/api/v1/types/story/items/1/revisions/2/extra"),
    ] {
        let response = call(&app, method.clone(), path, Some(&text), None, &[]).await;
        assert_code(&response, 404, "route_not_found");
    }
    // The index names the description.
    let index = get(&app, "/api/v1", None).await.json();
    assert_eq!(index["openapi"], "/api/v1/openapi.json");
    assert_eq!(index["authenticated"], false);
}

#[corlith_db::test]
async fn menus_paths_files_and_types_read_as_the_site_shows_them(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    roles(ctx).await;
    let reader = user(ctx, "reader1", &["reader"]).await;
    let text = token(ctx, reader.id, None).await;
    let types = get(&app, "/api/v1/types", Some(&text)).await.json();
    let names: BTreeSet<&str> = types["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(
        names.contains("story") && names.contains("article"),
        "{types}"
    );
    let story_type = get(&app, "/api/v1/types/story", Some(&text)).await.json();
    assert_eq!(story_type["fields"][0]["type"], "formatted_text");
    let menus = get(&app, "/api/v1/menus", Some(&text)).await;
    assert_eq!(menus.status, StatusCode::OK, "{}", menus.text());
    assert_code(
        &get(&app, "/api/v1/menus/no_such_menu", Some(&text)).await,
        404,
        "not_found",
    );
    assert_code(
        &get(
            &app,
            &format!("/api/v1/files/{}", Uuid::now_v7()),
            Some(&text),
        )
        .await,
        404,
        "not_found",
    );
    // Paths: the alias of a hidden item answers like an unknown path.
    corlith_kernel::paths::save_pattern(
        ctx,
        &Actor::testing_operator(),
        "content",
        "story",
        "stories/{title}",
        "",
        "",
    )
    .await
    .expect("pattern");
    // Published once (a draft has no generated alias: twentieth review L2), then hidden.
    let hidden = story(ctx, None, "Hidden", true, json!({})).await;
    let stored = ctx.entities.get_raw(hidden).await.expect("stored");
    let mut data = EntityData::new("Hidden").published(false);
    data.fields = stored.fields.clone();
    ctx.entities
        .update(hidden, stored.revision_id, data, RevisionMeta::default())
        .await
        .expect("hidden");
    let shown = story(ctx, None, "Shown", true, json!({})).await;
    let found = get(
        &app,
        "/api/v1/paths/resolve?path=/stories/shown",
        Some(&text),
    )
    .await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.text());
    assert_eq!(found.json()["kind"], "item");
    assert_eq!(found.json()["item"], shown.to_string());
    assert_eq!(found.json()["type"], "story");
    assert_eq!(found.json()["entity_type"], "content");
    let hidden_answer = get(
        &app,
        "/api/v1/paths/resolve?path=/stories/hidden",
        Some(&text),
    )
    .await;
    let unknown = get(
        &app,
        "/api/v1/paths/resolve?path=/no-such-page",
        Some(&text),
    )
    .await;
    assert_code(&hidden_answer, 404, "not_found");
    assert_eq!(hidden_answer.text(), unknown.text());
    assert_eq!(
        ctx.paths
            .alias_of("content", hidden)
            .await
            .expect("alias")
            .as_deref(),
        Some("/stories/hidden")
    );
    // A redirect answers with where it goes.
    corlith_kernel::paths::save_redirect(
        ctx,
        &Actor::testing_operator(),
        None,
        "/old-shown",
        "/stories/shown",
        301,
    )
    .await
    .expect("redirect");
    let moved = get(&app, "/api/v1/paths/resolve?path=/old-shown", Some(&text))
        .await
        .json();
    assert_eq!(moved["kind"], "redirect");
    assert_eq!(moved["location"], "/stories/shown");
    assert_eq!(moved["status"], 301);
    // A former address of an item is a permanent redirect, but not while it leads to the home
    // page, which another item may be tomorrow (sixty-ninth review BJ6).
    let alias = ctx
        .paths
        .store()
        .alias_of("content", shown, "und")
        .await
        .expect("reads")
        .expect("an alias");
    corlith_kernel::paths::set_alias(ctx, &Actor::testing_operator(), alias.id, "/shown-now")
        .await
        .expect("moved");
    for (home_page, status, location) in [
        (String::new(), 301, "/shown-now"),
        (format!("item:{shown}"), 302, "/"),
    ] {
        ctx.save_site(corlith_kernel::SiteConfig {
            home_page,
            ..ctx.site().await.expect("site")
        })
        .await
        .expect("saved");
        let path = "/api/v1/paths/resolve?path=/stories/shown";
        let moved = get(&app, path, Some(&text)).await.json();
        assert_eq!(moved["kind"], "redirect", "{moved}");
        assert_eq!(moved["status"], status, "{moved}");
        assert_eq!(moved["location"], location, "{moved}");
    }
    assert_code(
        &get(&app, "/api/v1/paths/resolve", Some(&text)).await,
        400,
        "invalid_query",
    );
    // Tokens of the caller.
    let tokens = get(&app, "/api/v1/tokens", Some(&text)).await.json();
    assert_eq!(tokens["total"], 1);
    assert!(
        !tokens
            .to_string()
            .contains(text.rsplit_once('_').expect("shape").1)
    );
}

#[corlith_db::test]
async fn hidden_fields_are_not_shown_filtered_sorted_or_written(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    roles(ctx).await;
    // Field access: `rating` only for those who see unpublished content.
    ctx.hooks.register(
        "entity.content.story.view_fields",
        "test",
        HookBus::DEFAULT_PRIORITY,
        handler_fn(|payload: Value| async move {
            let privileged = payload["context"]["permissions"]
                .as_array()
                .is_some_and(|list| list.iter().any(|p| p == "content.view_unpublished"));
            Ok(if privileged {
                json!({})
            } else {
                json!({ "hidden": ["rating"] })
            })
        }),
    );
    // The entry form: `rating` is not offered to signed-in callers.
    ctx.hooks.register(
        "entity.content.story.prepare_form",
        "test",
        HookBus::DEFAULT_PRIORITY,
        handler_fn(|payload: Value| async move {
            let kept: Vec<Value> = payload["components"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|component| component["key"] != "field:rating")
                .collect();
            Ok(json!({ "components": kept }))
        }),
    );
    let reader = token(ctx, user(ctx, "reader1", &["reader"]).await.id, None).await;
    let editor = token(ctx, user(ctx, "editor1", &["editor"]).await.id, None).await;
    let writer = token(ctx, user(ctx, "writer1", &["writer"]).await.id, None).await;
    let id = story(ctx, None, "Rated", true, json!({ "rating": 42 })).await;
    let path = format!("/api/v1/types/story/items/{id}");

    let as_reader = get(&app, &path, Some(&reader)).await;
    assert_eq!(as_reader.status, StatusCode::OK, "{}", as_reader.text());
    assert!(
        as_reader.json()["item"]["fields"].get("rating").is_none(),
        "{}",
        as_reader.text()
    );
    let as_editor = get(&app, &path, Some(&editor)).await.json();
    assert_eq!(as_editor["item"]["fields"]["rating"], 42);
    // Which items match a hidden field would reveal its values: no field conditions or sorts.
    for probe in ["?where.rating.eq=42", "?order=rating:asc"] {
        assert_code(
            &get(
                &app,
                &format!("/api/v1/types/story/items{probe}"),
                Some(&reader),
            )
            .await,
            400,
            "invalid_query",
        );
    }
    let titled = get(
        &app,
        "/api/v1/types/story/items?where.title.contains=Rated",
        Some(&reader),
    )
    .await;
    assert_eq!(titled.json()["total"], 1, "{}", titled.text());
    assert!(titled.json()["items"][0]["fields"].get("rating").is_none());
    // Writes are held to the entry form.
    let refused = call(
        &app,
        Method::POST,
        "/api/v1/types/story/items",
        Some(&writer),
        Some(&json!({ "title": "x", "fields": { "rating": 1 } })),
        &[],
    )
    .await;
    assert_code(&refused, 422, "validation_failed");
    assert!(refused.json()["error"]["fields"]["fields.rating"].is_array());
    let etag = get(&app, &path, Some(&editor))
        .await
        .header("etag")
        .expect("etag")
        .to_owned();
    let patch = call(
        &app,
        Method::PATCH,
        &path,
        Some(&editor),
        Some(&json!({ "fields": { "rating": 1 } })),
        &[("if-match", &etag)],
    )
    .await;
    assert_code(&patch, 422, "validation_failed");
    let retitled = call(
        &app,
        Method::PATCH,
        &path,
        Some(&editor),
        Some(&json!({ "title": "Renamed" })),
        &[("if-match", &etag)],
    )
    .await;
    assert_eq!(retitled.status, StatusCode::OK, "{}", retitled.text());
    let stored = ctx.entities.get_raw(id).await.expect("stored");
    assert_eq!(
        stored.fields.get("rating"),
        Some(&json!(42)),
        "a field not offered keeps its value"
    );
    assert_eq!(stored.title, "Renamed");
}

/// A reference to an item the caller may not view is in no answer, and writing back what was read
/// loses none (eighty-fourth review BZ4): an editor who may change stories and view published
/// content only.
#[corlith_db::test]
async fn references_to_hidden_items_are_neither_told_nor_lost(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    roles(ctx).await;
    let related = |called: &str| {
        FieldDefinition::new(name(called), called, name("entity_reference"))
            .settings(json!({ "target_type": "content", "on_delete": "set_null" }))
    };
    let book = Subtype::new(name("content"), name("book"), "Book")
        .with_field(related("lead"))
        .with_field(related("authors").cardinality(Cardinality::Unlimited));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), book)
        .await
        .expect("subtype");
    role(
        ctx,
        "corrector",
        &[
            "admin.access",
            "content.view_published",
            "content.book.edit_any",
            "api.tokens.own",
        ],
    )
    .await;
    let text = token(ctx, user(ctx, "cora", &["corrector"]).await.id, None).await;
    let ada = story(ctx, None, "Ada", true, json!({})).await;
    let zora = story(ctx, None, "Zora", false, json!({})).await;
    let yves = story(ctx, None, "Yves", false, json!({})).await;
    let bert = story(ctx, None, "Bert", true, json!({})).await;
    let data = EntityData {
        title: "Tales".to_owned(),
        status: true,
        fields: json!({ "lead": zora, "authors": [ada, zora, yves, bert] })
            .as_object()
            .cloned()
            .expect("fields"),
        ..EntityData::default()
    };
    let id = corlith_kernel::text::as_site(ctx.entities.create(
        NewEntity::new(name("content"), name("book"), data),
        RevisionMeta::new(None, "Created"),
    ))
    .await
    .expect("book")
    .id;
    let path = format!("/api/v1/types/book/items/{id}");
    let hidden = [zora.to_string(), yves.to_string()];
    let read = async || {
        let one = get(&app, &path, Some(&text)).await;
        assert_eq!(one.status, StatusCode::OK, "{}", one.text());
        for id in &hidden {
            assert!(!one.text().contains(id), "{}", one.text());
        }
        let etag = one.header("etag").expect("etag").to_owned();
        (one.json()["item"].clone(), etag)
    };
    let (shown, etag) = read().await;
    assert_eq!(shown["editable"], json!(true), "{shown}");
    assert_eq!(shown["fields"]["authors"], json!([ada, bert]), "{shown}");
    assert_eq!(shown["fields"]["lead"], Value::Null, "{shown}");
    let revision = shown["revision"].as_str().expect("revision").to_owned();
    for more in [
        "/api/v1/types/book/items".to_owned(),
        format!("{path}/revisions/{revision}"),
    ] {
        let answer = get(&app, &more, Some(&text)).await;
        assert_eq!(answer.status, StatusCode::OK, "{more}: {}", answer.text());
        assert!(answer.text().contains(&ada.to_string()), "{more}");
        for id in &hidden {
            assert!(!answer.text().contains(id), "{more}: {}", answer.text());
        }
    }
    let stored = async || {
        let item = ctx.entities.get_raw(id).await.expect("stored");
        (item.fields["lead"].clone(), item.fields["authors"].clone())
    };
    let write = async |etag: &str, fields: Value| {
        let body = json!({ "fields": fields });
        let headers = [("if-match", etag)];
        let saved = call(
            &app,
            Method::PATCH,
            &path,
            Some(&text),
            Some(&body),
            &headers,
        )
        .await;
        assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
        for id in &hidden {
            assert!(!saved.text().contains(id), "{}", saved.text());
        }
    };
    // Written back as read: nothing is lost, each is where it was.
    write(
        &etag,
        json!({ "lead": null, "authors": shown["fields"]["authors"] }),
    )
    .await;
    assert_eq!(
        stored().await,
        (json!(zora), json!([ada, zora, yves, bert]))
    );
    // Taking out the ones that are seen leaves the others; one more is added after them.
    let (_, etag) = read().await;
    write(&etag, json!({ "authors": [bert] })).await;
    assert_eq!(stored().await.1, json!([bert, zora, yves]));
    let (_, etag) = read().await;
    write(&etag, json!({ "authors": null })).await;
    assert_eq!(stored().await.1, json!([zora, yves]));
    // A field for one item takes the one that is named for it.
    let (_, etag) = read().await;
    write(&etag, json!({ "lead": ada })).await;
    assert_eq!(stored().await.0, json!(ada));
}

/// A field of at most two items holds one the caller sees and one hidden, and the caller writes two:
/// refused, rather than that the hidden one is lost unseen. That tells that something hidden is in
/// it, not what (eighty-fifth review CB4: accepted, and the guide says so).
#[corlith_db::test]
async fn cb4_a_full_field_refuses_rather_than_lose_a_hidden_item(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    roles(ctx).await;
    let two = Cardinality::Limited(std::num::NonZeroU32::new(2).expect("two"));
    let authors = FieldDefinition::new(name("authors"), "Authors", name("entity_reference"))
        .settings(json!({ "target_type": "content", "on_delete": "set_null" }))
        .cardinality(two);
    let book = Subtype::new(name("content"), name("book"), "Book").with_field(authors);
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), book)
        .await
        .expect("subtype");
    role(
        ctx,
        "corrector",
        &[
            "admin.access",
            "content.view_published",
            "content.book.edit_any",
            "api.tokens.own",
        ],
    )
    .await;
    let text = token(ctx, user(ctx, "cora", &["corrector"]).await.id, None).await;
    let ada = story(ctx, None, "Ada", true, json!({})).await;
    let zora = story(ctx, None, "Zora", false, json!({})).await;
    let bert = story(ctx, None, "Bert", true, json!({})).await;
    for (held, full) in [(json!([ada]), false), (json!([ada, zora]), true)] {
        let data = EntityData {
            title: "Tales".to_owned(),
            status: true,
            fields: json!({ "authors": held })
                .as_object()
                .cloned()
                .expect("fields"),
            ..EntityData::default()
        };
        let id = corlith_kernel::text::as_site(ctx.entities.create(
            NewEntity::new(name("content"), name("book"), data),
            RevisionMeta::new(None, "Created"),
        ))
        .await
        .expect("book")
        .id;
        let path = format!("/api/v1/types/book/items/{id}");
        let one = get(&app, &path, Some(&text)).await;
        assert_eq!(one.json()["item"]["fields"]["authors"], json!([ada]));
        let etag = one.header("etag").expect("etag").to_owned();
        let body = json!({ "fields": { "authors": [ada, bert] } });
        let saved = call(
            &app,
            Method::PATCH,
            &path,
            Some(&text),
            Some(&body),
            &[("if-match", &etag)],
        )
        .await;
        let stored = ctx.entities.get_raw(id).await.expect("stored").fields["authors"].clone();
        if full {
            assert_eq!(saved.status, StatusCode::UNPROCESSABLE_ENTITY);
            assert!(!saved.text().contains(&zora.to_string()));
            assert_eq!(stored, held, "nothing is lost");
        } else {
            assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
            assert_eq!(stored, json!([ada, bert]));
        }
    }
}
