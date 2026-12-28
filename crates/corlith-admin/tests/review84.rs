//! Attacks of the eighty-fourth review, part 1: links that share a preview of an item, and the
//! page a sign-up goes on to.

mod common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ConnectInfo;
use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::{NewRole, RoleLoan, RoleUpdate, User, UserStatus};
use corlith_cache::ManualClock;
use corlith_core::settings::Registration;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Func, Query};
use corlith_entity::{Entity, FieldDefinition, Subtype};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::editorial::share::{
    self, FAILURES_PER_MINUTE, LINKS, PUBLISHING_SHARE_PREVIEWS,
};
use corlith_kernel::governance::api_tokens::{self, NewToken};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::media::NewUpload;
use corlith_kernel::{App, AppContext, EntityEdit};
use corlith_mail::testing::MemoryTransport;
use corlith_media::Visibility;
use serde_json::{Value, json};
use uuid::Uuid;

const EDITOR: [&str; 7] = [
    "admin.access",
    "content.story.create",
    "content.story.edit_any",
    "content.story.delete_any",
    "content.view_published",
    "content.view_unpublished",
    PUBLISHING_SHARE_PREVIEWS,
];

struct Site {
    app: App,
    /// As the tests have it: it writes where the site's own handle may not.
    db: Db,
    ctx: AppContext,
    clock: Arc<ManualClock>,
    ada: User,
    root: User,
}

impl Site {
    async fn new(db: Db) -> Self {
        let clock = ManualClock::new(chrono::Utc::now());
        let kept = Arc::clone(&clock);
        let app = app_with(db.clone(), |builder| {
            builder
                .clock(clock)
                // One session of several can be ended.
                .database_sessions()
                .settings(|settings| settings.api.enabled = true)
        })
        .await;
        Self::of(app, db, kept).await
    }

    async fn of(app: App, db: Db, clock: Arc<ManualClock>) -> Self {
        let ctx = app.context().clone();
        let story = Subtype::new(name("content"), name("story"), "Story")
            .with_field(FieldDefinition::new(name("body"), "Body", name("text")))
            .with_field(FieldDefinition::new(name("paper"), "Paper", name("file")));
        ctx.entity_access
            .create_subtype(&Actor::testing_operator(), story)
            .await
            .expect("subtype");
        role(&ctx, "sharer", &EDITOR).await;
        let root = admin(&ctx).await;
        let ada = user(&ctx, "ada", &["sharer"]).await;
        Self {
            app,
            db,
            ctx,
            clock,
            ada,
            root,
        }
    }

    async fn item(&self, title: &str, published: bool, fields: Value) -> Entity {
        let root = self.ctx.access.principal_for(Some(self.root.id)).await;
        let Value::Object(fields) = fields else {
            panic!("fields are an object")
        };
        let edit = EntityEdit {
            title: title.to_owned(),
            published,
            fields,
        };
        self.ctx
            .entity_access
            .create(&root.expect("root"), name("content"), name("story"), edit)
            .await
            .expect("item")
    }

    /// A link to `item` that `client` makes on its page, for `days`.
    async fn link(&self, client: &mut TestClient, item: Uuid, days: i64) -> String {
        let url = format!("/admin/content/content/{item}/share-links");
        let response = client
            .inertia_json(Method::POST, &url, &json!({ "days": days }))
            .await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.text());
        let page = response.page();
        page.props["created"]["address"]
            .as_str()
            .unwrap_or_else(|| panic!("{:?}", page.props["created"]))
            .to_owned()
    }

    /// How many links are stored, opened or not.
    async fn stored(&self) -> i64 {
        let count = Query::select()
            .expr(Func::count(Expr::col("id")))
            .from(LINKS)
            .to_owned();
        let (count,): (i64,) = self.db.fetch_one(&count).await.expect("counts");
        count
    }

    /// Whether `address` shows its item to somebody who is not signed in.
    async fn shows(&self, address: &str) -> bool {
        let mut visitor = TestClient::new(self.app.router());
        let response = visitor.inertia_get(local(address)).await;
        match response.status {
            StatusCode::OK => true,
            StatusCode::NOT_FOUND => false,
            other => panic!("{other}: {}", response.text()),
        }
    }
}

/// The path and query of `address`.
fn local(address: &str) -> &str {
    let start = address.find("/shared-preview/").expect("a preview address");
    &address[start..]
}

/// `address` asked for from `peer`.
async fn from(app: &App, address: String, peer: &'static str) -> StatusCode {
    let mut request = corlith_http::testing::inertia_get(&address, None)
        .body(axum::body::Body::empty())
        .expect("request");
    let peer: SocketAddr = peer.parse().expect("an address");
    request.extensions_mut().insert(ConnectInfo(peer));
    TestClient::new(app.router()).send(request).await.status
}

// ---------------------------------------------------------------------------------------------
// BY1: a link comes back with its maker's permission
// ---------------------------------------------------------------------------------------------

/// "It also ends with … their permission", and "the permission given back later does not bring
/// old links back": so it is only while somebody opens the link, or the hourly job comes by,
/// between the two.
#[corlith_db::test]
async fn by1_a_link_stays_ended_when_its_makers_permission_is_given_back(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    let link = site.link(&mut ada, draft.id, 7).await;
    assert!(site.shows(&link).await);
    let grant = async |held: Vec<&str>| {
        let held: Vec<String> = held.into_iter().map(str::to_owned).collect();
        let grants = [("sharer".to_owned(), held)].into();
        let operator = Actor::testing_operator();
        corlith_kernel::governance::save_grants(&site.ctx, &operator, grants, true, &[])
            .await
            .expect("granted");
    };
    let mut without = EDITOR.to_vec();
    without.retain(|one| *one != PUBLISHING_SHARE_PREVIEWS);
    grant(without).await;
    // Nobody opens the link meanwhile, and the hourly job has not come by.
    grant(EDITOR.to_vec()).await;
    assert!(
        !site.shows(&link).await,
        "a link made before the permission was taken away shows the item again"
    );
}

/// The same for the role itself: taken from the account, and given to it again.
#[corlith_db::test]
async fn by1_a_link_is_gone_with_the_role_of_its_maker(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    let link = site.link(&mut ada, draft.id, 7).await;
    // As the people page does it: the role is taken, and given back.
    for roles in [vec![], vec!["sharer".to_owned()]] {
        let change = corlith_kernel::governance::UserChange {
            username: "ada".into(),
            email: "ada@example.com".into(),
            password: None,
            status: corlith_auth::UserStatus::Active,
            roles: roles.into_iter().collect(),
        };
        let operator = Actor::testing_operator();
        corlith_kernel::governance::update_user(&site.ctx, &operator, site.ada.id, change, &[])
            .await
            .expect("changed");
        // Gone with the change that takes it: whether the credential epoch moves too, as it does
        // here, is another matter.
        assert_eq!(site.stored().await, 0);
    }
    assert!(
        !site.shows(&link).await,
        "a link made before the role was taken away shows the item again"
    );
}

/// Whatever takes the right away for a time, nobody opening a link meanwhile: the links are gone
/// with it, and stay gone.
#[corlith_db::test]
async fn by1_what_comes_back_brings_no_link_back(db: Db) {
    use corlith_auth::UserStatus;
    use corlith_kernel::governance::{self, agents};
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let operator = Actor::testing_operator();
    let draft = site.item("Draft", false, json!({})).await;
    let root = ctx.access.principal_for(Some(site.root.id)).await;
    let root = root.expect("root");
    // Another's link, and one of ada's own made in a session, stay as long as theirs do.
    let content = name("content");
    let unattended = Actor::unattended(site.root.id);
    let other = share::make(ctx, &root, &unattended, &content, draft.id, None).await;
    let other = other.expect("made").address().to_owned();
    let mut ada = login(&site.app, "ada").await;
    let own = site.link(&mut ada, draft.id, 7).await;
    assert_eq!(site.stored().await, 2);

    // An agent paused by itself, and with all of them; resumed.
    let (agent, link) = agent_link(&site, draft.id, "helper").await;
    assert_eq!(site.stored().await, 3);
    agents::pause(ctx, &operator, agent).await.expect("paused");
    assert_eq!(site.stored().await, 2, "gone with the pause itself");
    agents::resume(ctx, &operator, agent)
        .await
        .expect("resumed");
    assert!(!site.shows(&link).await);
    let (_, link) = agent_link(&site, draft.id, "second").await;
    agents::pause_all(ctx, &operator).await.expect("paused");
    assert_eq!(site.stored().await, 2);
    agents::resume_all(ctx, &operator).await.expect("resumed");
    assert!(!site.shows(&link).await);
    assert!(site.shows(&own).await && site.shows(&other).await);

    // The account blocked, and let in again.
    for status in [UserStatus::Blocked, UserStatus::Active] {
        governance::set_user_status(ctx, &operator, site.ada.id, status)
            .await
            .expect("changed");
        assert_eq!(site.stored().await, 1);
    }
    assert!(!site.shows(&own).await && site.shows(&other).await);
}

/// An agent of ada's named `called`, and a link to `item` it made.
async fn agent_link(site: &Site, item: Uuid, called: &str) -> (Uuid, String) {
    use corlith_kernel::governance::agents;
    let (ctx, operator) = (&site.ctx, Actor::testing_operator());
    let new = agents::NewAgent {
        name: called.into(),
        owner: site.ada.id,
        budgets: agents::Budgets::default(),
    };
    let agent = agents::create(ctx, &operator, new).await.expect("agent");
    let new = agents::NewAgentToken {
        name: "own".into(),
        scopes: EDITOR.map(str::to_owned).to_vec(),
        expires_in_days: None,
    };
    let token = agents::create_token(ctx, &operator, agent.id, new).await;
    let token = token.expect("token").token.expose().to_owned();
    let input = json!({ "type": "story", "id": item });
    let made = call_tool(&site.app, &token, "content.share_preview", &input).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    let link = found(&made.json(), "address").expect("an address");
    (agent.id, link)
}

/// Signing out everywhere ends the links too, and the session that is over makes no new one: a
/// request that was let in before is held to the epoch it came with.
#[corlith_db::test]
async fn by3_a_session_that_was_ended_makes_no_link(db: Db) {
    use corlith_kernel::governance::{Origin, Source};
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    let ada = ctx.access.principal_for(Some(site.ada.id)).await;
    let ada = ada.expect("ada");
    let epoch = ctx.users.credential_epoch(site.ada.id).await;
    let origin = Origin::testing_session(epoch.expect("epoch"));
    let let_in = Actor::for_request(&ada, origin, Source::Admin);
    let content = name("content");
    let link = share::make(ctx, &ada, &let_in, &content, draft.id, None).await;
    let link = link.expect("made").address().to_owned();
    assert!(site.shows(&link).await);
    let gate = corlith_auth::testing::authorized();
    ctx.users
        .end_sessions(&gate, site.ada.id)
        .await
        .expect("ended");
    assert!(!site.shows(&link).await);
    let late = share::make(ctx, &ada, &let_in, &content, draft.id, None).await;
    assert!(
        matches!(late, Err(corlith_core::Error::AccessDenied(_))),
        "{late:?}"
    );
    assert_eq!(site.stored().await, 0);
}

/// The hourly job and the lists go by the same rule as opening a link.
#[corlith_db::test]
async fn by3_the_list_and_the_hourly_job_know_what_has_ended(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    site.link(&mut ada, draft.id, 7).await;
    let gate = corlith_auth::testing::authorized();
    // Behind the gate's back, so that nothing deletes the link with it.
    ctx.users
        .end_sessions(&gate, site.ada.id)
        .await
        .expect("ended");
    let root = ctx.access.principal_for(Some(site.root.id)).await;
    let listed = share::list(ctx, &root.expect("root"), &name("content"), draft.id).await;
    assert_eq!(listed.expect("lists"), []);
    assert_eq!(site.stored().await, 1);
    assert_eq!(share::prune(ctx).await.expect("prunes"), 1);
    assert_eq!(site.stored().await, 0);
}

// ---------------------------------------------------------------------------------------------
// One's own links
// ---------------------------------------------------------------------------------------------

/// Everybody sees the links they made themselves on their security page, and withdraws them there:
/// no other account's, and never an address.
#[corlith_db::test]
async fn a_person_sees_and_withdraws_their_own_links(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let first = site.item("First", false, json!({})).await;
    let second = site.item("Second", false, json!({})).await;
    let mut root = login(&site.app, "root").await;
    let roots = site.link(&mut root, first.id, 7).await;
    let mut ada = login(&site.app, "ada").await;
    let own = site.link(&mut ada, first.id, 7).await;
    let (_, by_token) = token_link(&site, second.id, None).await;
    let rows = async |client: &mut TestClient, page: &str| -> Vec<Value> {
        let page = client.inertia_get(page).await.page();
        assert_eq!(page.props["preview_links"]["complete"], true);
        let text = page.props["preview_links"].to_string();
        assert!(!text.contains("token=") && !text.contains("http"), "{text}");
        let links = page.props["preview_links"]["links"].as_array();
        links.expect("links").clone()
    };
    let links = rows(&mut ada, "/account/security").await;
    assert_eq!(rows(&mut ada, "/admin/account/security").await, links);
    let titles: Vec<_> = links
        .iter()
        .map(|link| (link["title"].clone(), link["by_token"].clone()))
        .collect();
    assert_eq!(
        titles,
        [
            (json!("Second"), json!(true)),
            (json!("First"), json!(false))
        ]
    );
    let theirs = rows(&mut root, "/account/security").await;
    assert_eq!(theirs.len(), 1);

    // Not another's, though its id is known; and nobody who is not signed in.
    let id = |link: &Value| link["id"].as_str().expect("an id").to_owned();
    let page = "/account/security";
    let foreign = format!("{page}/preview-links/{}", id(&theirs[0]));
    let nothing = json!({});
    let tried = ada.inertia_json(Method::DELETE, &foreign, &nothing).await;
    assert_redirect(&tried, 303, page);
    let mut nobody = visitor(&site.app).await;
    let all = format!("{page}/preview-links");
    nobody.inertia_json(Method::DELETE, &all, &nothing).await;
    assert!(site.shows(&roots).await && site.shows(&own).await);

    let one = format!("{page}/preview-links/{}", id(&links[1]));
    let done = ada.inertia_json(Method::DELETE, &one, &nothing).await;
    assert_redirect(&done, 303, page);
    assert!(!site.shows(&own).await && site.shows(&by_token).await);

    // Without the permission to view it the title is not told; the link can still be withdrawn.
    let blind = Query::delete()
        .from_table("role_permissions")
        .and_where(Expr::col("role").eq("sharer"))
        .and_where(Expr::col("permission").is_not_in(["admin.access", PUBLISHING_SHARE_PREVIEWS]))
        .to_owned();
    site.db.execute(&blind).await.expect("blind");
    let links = rows(&mut ada, page).await;
    assert_eq!(links.len(), 1);
    assert_eq!(links[0]["title"], Value::Null);
    let all = "/admin/account/security/preview-links";
    let done = ada.inertia_json(Method::DELETE, all, &nothing).await;
    assert_redirect(&done, 303, "/admin/account/security");
    assert!(!site.shows(&by_token).await);
    assert!(site.shows(&roots).await, "another's stays");
    // An agent or a token has no such page: neither may ask for a person.
    let token = Actor::unattended(site.ada.id);
    assert!(share::withdraw_own(ctx, &token, None).await.is_err());
}

/// Whoever may edit an item but not see it unpublished (a module says so) shares no preview of it.
#[corlith_db::test]
async fn who_may_not_view_it_unpublished_shares_no_preview(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    ctx.hooks.register(
        corlith_kernel::access::HOOK_ENTITY_ACCESS,
        "test",
        0,
        corlith_core::handler_fn(move |mut asked: Value| {
            let hidden =
                asked["operation"] == json!("view") && asked["entity"]["status"] == json!(false);
            async move {
                if hidden {
                    asked["allowed"] = json!(false);
                }
                Ok(asked)
            }
        }),
    );
    let ada = ctx.access.principal_for(Some(site.ada.id)).await;
    let ada = ada.expect("ada");
    let latest = ctx.entity_access.load_latest(&ada, draft.id).await;
    latest.expect("she may edit it");
    let actor = Actor::unattended(site.ada.id);
    let made = share::make(ctx, &ada, &actor, &name("content"), draft.id, None).await;
    assert!(
        matches!(made, Err(corlith_core::Error::NotFound(_))),
        "{made:?}"
    );
    let listed = share::list(ctx, &ada, &name("content"), draft.id).await;
    assert!(listed.is_err(), "{listed:?}");
}

// ---------------------------------------------------------------------------------------------
// BY2: the count of wrong addresses refuses good ones
// ---------------------------------------------------------------------------------------------

/// A page with many private files, or many people behind one address, ask at the same moment: each
/// request is counted as a wrong one until it is found to be good.
#[corlith_db::test]
async fn by2_a_good_link_is_not_refused_for_being_opened_often_at_once(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    let good = local(&site.link(&mut ada, draft.id, 7).await).to_owned();
    let mut asked = tokio::task::JoinSet::new();
    for _ in 0..FAILURES_PER_MINUTE + 10 {
        let (app, good) = (site.app.router(), good.clone());
        asked.spawn(async move {
            let mut request = corlith_http::testing::inertia_get(&good, None)
                .body(axum::body::Body::empty())
                .expect("request");
            let peer: SocketAddr = "192.0.2.7:4000".parse().expect("an address");
            request.extensions_mut().insert(ConnectInfo(peer));
            TestClient::new(app).send(request).await.status
        });
    }
    let mut refused = 0;
    while let Some(status) = asked.join_next().await {
        match status.expect("ends") {
            StatusCode::OK => {}
            StatusCode::TOO_MANY_REQUESTS => refused += 1,
            other => panic!("{other}"),
        }
    }
    assert_eq!(refused, 0, "good requests answered 429, with no wrong one");
}

/// The private files of one page, as a browser asks for them over one connection.
#[corlith_db::test]
async fn by2_the_private_files_of_a_page_are_served_when_asked_for_at_once(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let root = ctx.access.principal_for(Some(site.root.id)).await;
    let root = root.expect("root");
    let upload = NewUpload {
        filename: "secret.txt".into(),
        declared_type: None,
        visibility: Visibility::Private,
    };
    let actor = Actor::unattended(site.root.id);
    let stored = ctx
        .media
        .upload(ctx, &root, &actor, None, upload, "the plan".as_bytes())
        .await
        .expect("uploads");
    let fields = json!({ "paper": { "file_id": stored.id } });
    let draft = site.item("With a paper", false, fields).await;
    let mut admin = login(&site.app, "root").await;
    let address = site.link(&mut admin, draft.id, 7).await;
    let mut visitor = TestClient::new(site.app.router());
    let page = visitor.inertia_get(local(&address)).await.page();
    let own = page.props["media"][stored.id.to_string()]["url"]
        .as_str()
        .expect("an address")
        .to_owned();
    let mut asked = tokio::task::JoinSet::new();
    // As many as a gallery of the item would have.
    for _ in 0..FAILURES_PER_MINUTE + 10 {
        let (app, own) = (site.app.router(), own.clone());
        asked.spawn(async move {
            let mut request = corlith_http::testing::request(Method::GET, &own)
                .body(axum::body::Body::empty())
                .expect("request");
            let peer: SocketAddr = "192.0.2.7:4000".parse().expect("an address");
            request.extensions_mut().insert(ConnectInfo(peer));
            TestClient::new(app).send(request).await.status
        });
    }
    let mut refused = 0;
    while let Some(status) = asked.join_next().await {
        if status.expect("ends") == StatusCode::TOO_MANY_REQUESTS {
            refused += 1;
        }
    }
    assert_eq!(refused, 0, "files of the page answered 429");
}

/// Wrong addresses asked for at once are each looked up before any is charged; no more of them than
/// the limit are told that they are wrong.
#[corlith_db::test]
async fn by2_many_guesses_at_once_are_stopped_at_the_limit(db: Db) {
    let site = Arc::new(Site::new(db).await);
    let mut asked = tokio::task::JoinSet::new();
    for guess in 0..FAILURES_PER_MINUTE * 3 {
        let site = Arc::clone(&site);
        asked.spawn(async move {
            let guess = format!("/shared-preview/item?token={guess:064x}");
            from(&site.app, guess, "192.0.2.7:4000").await
        });
    }
    let mut told = 0;
    while let Some(status) = asked.join_next().await {
        match status.expect("ends") {
            StatusCode::NOT_FOUND => told += 1,
            StatusCode::TOO_MANY_REQUESTS => {}
            other => panic!("{other}"),
        }
    }
    assert_eq!(told, FAILURES_PER_MINUTE);
}

/// Held: the count is by the address, not by its network.
#[corlith_db::test]
async fn another_address_of_the_network_is_not_held_up(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    let good = local(&site.link(&mut ada, draft.id, 7).await).to_owned();
    for guess in 0..FAILURES_PER_MINUTE + 5 {
        let guess = format!("/shared-preview/item?token={guess:064x}");
        from(&site.app, guess, "192.0.2.7:4000").await;
    }
    let shut = from(&site.app, good.clone(), "192.0.2.7:5000").await;
    assert_eq!(shut, StatusCode::TOO_MANY_REQUESTS);
    let neighbour = from(&site.app, good.clone(), "192.0.2.9:5000").await;
    assert_eq!(neighbour, StatusCode::OK, "another address of the network");
}

// ---------------------------------------------------------------------------------------------
// BY3: a link outlives what it was made with
// ---------------------------------------------------------------------------------------------

/// Whoever got into an account makes a link in its session, and another with an API token of the
/// account. The owner sets a new password, which ends every session and API token of the account.
/// Both links are still good.
#[corlith_db::test]
async fn by3_a_link_ends_with_the_session_or_token_it_was_made_with(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    let mut intruder = login(&site.app, "ada").await;
    let by_session = site.link(&mut intruder, draft.id, 7).await;
    let (token, by_token) = token_link(&site, draft.id, None).await;
    let gate = corlith_auth::testing::authorized();
    let changed = ctx
        .users
        .set_password(&gate, site.ada.id, "a quite different phrase 7");
    changed.await.expect("changed");
    // Both are over.
    let after = intruder.inertia_get("/admin/account/security").await;
    assert_ne!(after.status, StatusCode::OK, "the session is over");
    let input = json!({ "type": "story", "id": draft.id });
    let later = call_tool(&site.app, &token, "content.preview_links", &input).await;
    assert_eq!(later.status, StatusCode::UNAUTHORIZED, "the token is over");
    let shown = (site.shows(&by_session).await, site.shows(&by_token).await);
    assert_eq!(
        shown,
        (false, false),
        "links made in a session and with a token that were ended still show the item"
    );
}

/// A link made with an API token that has run out (not revoked) is still good.
#[corlith_db::test]
async fn by3_a_link_ends_when_the_token_it_was_made_with_runs_out(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let (token, link) = token_link(&site, draft.id, Some(1)).await;
    assert!(site.shows(&link).await);
    let past = corlith_db::Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::hours(1));
    let run_out = Query::update()
        .table("api_tokens")
        .value("expires_at", past)
        .to_owned();
    site.db.execute(&run_out).await.expect("run out");
    let input = json!({ "type": "story", "id": draft.id });
    let later = call_tool(&site.app, &token, "content.preview_links", &input).await;
    assert_eq!(later.status, StatusCode::UNAUTHORIZED, "the token ran out");
    assert!(
        !site.shows(&link).await,
        "a link made with a token that ran out still shows the item"
    );
}

/// An API token of ada's, good for `days`, and a link to `item` made with it.
async fn token_link(site: &Site, item: Uuid, days: Option<i64>) -> (String, String) {
    let new = NewToken {
        owner: site.ada.id,
        name: "own".into(),
        scopes: Some(EDITOR.map(str::to_owned).to_vec()),
        expires_in_days: days,
    };
    let token = api_tokens::create(&site.ctx, &Actor::testing_operator(), new)
        .await
        .expect("token");
    let token = token.token.expose().to_owned();
    let input = json!({ "type": "story", "id": item, "days": 7 });
    let made = call_tool(&site.app, &token, "content.share_preview", &input).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    let link = found(&made.json(), "address").expect("an address");
    (token, link)
}

/// The text under `key` anywhere in `value`.
fn found(value: &Value, key: &str) -> Option<String> {
    match value {
        Value::Object(map) => map
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| map.values().find_map(|inner| found(inner, key))),
        Value::Array(all) => all.iter().find_map(|inner| found(inner, key)),
        _ => None,
    }
}

async fn call_tool(app: &App, token: &str, tool: &str, input: &Value) -> TestResponse {
    let request = corlith_http::testing::request(Method::POST, &format!("/api/v1/tools/{tool}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(axum::body::Body::from(input.to_string()))
        .expect("request");
    TestClient::new(app.router()).send(request).await
}

// ---------------------------------------------------------------------------------------------
// What held
// ---------------------------------------------------------------------------------------------

/// The document of the page, as a browser gets it first: the token is in the page's own address
/// and nowhere else, and neither a refusal nor a wrong address is kept or tells another site.
#[corlith_db::test]
async fn the_document_of_a_shared_preview_has_its_token_once(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    let link = site.link(&mut ada, draft.id, 7).await;
    let token = link.split_once("token=").expect("a token").1.to_owned();
    let mut visitor = TestClient::new(site.app.router());
    let document = visitor.get(local(&link)).await;
    assert_eq!(document.status, StatusCode::OK);
    assert_eq!(document.header("cache-control"), Some("no-store"));
    assert_eq!(document.header("referrer-policy"), Some("no-referrer"));
    assert!(document.header_all("set-cookie").is_empty());
    let text = document.text();
    assert_eq!(text.matches(&token).count(), 1, "{text}");
    assert!(!text.contains("rel=\"canonical\""), "{text}");
    // A wrong address, and a refusal.
    let wrong = format!("/shared-preview/item?token={}", "ab".repeat(32));
    let missing = visitor.get(&wrong).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.header("cache-control"), Some("no-store"));
    for _ in 0..FAILURES_PER_MINUTE {
        visitor.get(&wrong).await;
    }
    let refused = visitor.get(local(&link)).await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(refused.header("cache-control"), Some("no-store"));
}

// ---------------------------------------------------------------------------------------------
// BY4: the page a sign-up goes on to
// ---------------------------------------------------------------------------------------------

const BASE: &str = "http://localhost:8080";
const NEW_PASSWORD: &str = "a brand new passphrase 42";

async fn app_with_mail(db: Db) -> (App, MemoryTransport) {
    let transport = MemoryTransport::new();
    let sent = transport.clone();
    let app = app_with(db, |builder| {
        builder
            .mail_transport(Arc::new(transport))
            .settings(|settings| settings.accounts.registration = Registration::Open)
    })
    .await;
    (app, sent)
}

async fn deliver(ctx: &AppContext) {
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("jobs run");
}

async fn post(client: &mut TestClient, path: &str, body: Value) -> TestResponse {
    client.inertia_json(Method::POST, path, &body).await
}

/// Somebody types another person's address into the sign-up form, with a page of their choice to
/// go on to. The owner of the address gets the site's own message; its link leads, after the
/// owner has chosen a password and signed in, to that page.
#[corlith_db::test]
async fn by4_a_stranger_does_not_choose_where_the_owners_link_goes_on_to(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    let chosen = "/oauth/authorize?client_id=somebody-elses&scope=openid+email";
    let mut stranger = visitor(&app).await;
    let body = json!({ "email": "victim@example.com", "to": chosen });
    post(&mut stranger, "/register", body).await;
    deliver(ctx).await;
    let mails = sent.sent();
    assert_eq!(mails.len(), 1);
    let text = mails[0].text.as_deref().expect("text body").to_owned();

    // The owner follows the link of the message, in a browser of their own.
    let link = text
        .split_whitespace()
        .find(|word| word.starts_with(&format!("{BASE}/verify?token=")))
        .expect("a link");
    let mut owner = visitor(&app).await;
    let page = owner.inertia_get(&link[BASE.len()..]).await.page();
    let token = page.props["token"].as_str().expect("a token").to_owned();
    let done = post(
        &mut owner,
        "/verify",
        json!({
            "token": token, "username": "victim",
            "password": NEW_PASSWORD, "password_confirmation": NEW_PASSWORD,
            "to": page.props.get("to"),
        }),
    )
    .await;
    let login = done.location().expect("to the sign-in page").to_owned();
    let form = owner.inertia_get(&login).await.page();
    let signed_in = post(
        &mut owner,
        "/login",
        json!({ "identifier": "victim", "password": NEW_PASSWORD, "to": form.props["to"] }),
    )
    .await;
    let went = signed_in
        .header("x-inertia-location")
        .or(signed_in.location())
        .map(str::to_owned);
    assert_ne!(
        went.as_deref(),
        Some(chosen),
        "the owner of the address was sent on to the page a stranger chose"
    );
}

/// The same for somebody who has an account already: the message "you already have an account"
/// carries a sign-in link that goes on to the stranger's page.
#[corlith_db::test]
async fn by4_a_stranger_does_not_choose_where_an_account_holders_sign_in_link_goes_on_to(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    user(ctx, "alice", &[]).await;
    let chosen = "/oauth/authorize?client_id=somebody-elses&scope=openid+email";
    let mut stranger = visitor(&app).await;
    let body = json!({ "email": "alice@example.com", "to": chosen });
    post(&mut stranger, "/register", body).await;
    deliver(ctx).await;
    let mails = sent.sent();
    assert_eq!(mails.len(), 1);
    let text = mails[0].text.as_deref().expect("text body").to_owned();
    let link = text
        .split_whitespace()
        .find(|word| word.starts_with(&format!("{BASE}/login")))
        .expect("a sign-in link")
        .to_owned();
    let mut alice = visitor(&app).await;
    let form = alice.inertia_get(&link[BASE.len()..]).await.page();
    let signed_in = post(
        &mut alice,
        "/login",
        json!({ "identifier": "alice", "password": PASSWORD, "to": form.props["to"] }),
    )
    .await;
    let went = signed_in
        .header("x-inertia-location")
        .or(signed_in.location())
        .map(str::to_owned);
    assert_ne!(
        went.as_deref(),
        Some(chosen),
        "an account holder was sent on to the page a stranger chose: {link}"
    );
}

// ---------------------------------------------------------------------------------------------
// Held: the new security page on the site links no design's sheet
// ---------------------------------------------------------------------------------------------

/// `/account/security` takes the password and shows the authenticator's secret and the recovery
/// codes: its document links no design's sheet, whatever the page says.
#[test]
fn the_security_page_of_the_site_links_no_designs_sheet() {
    use corlith_http::PageStyles;
    use corlith_kernel::themes::ThemeStyles;
    for component in ["Auth/Security", "Auth/TwoStepSetup", "Auth/TwoStepCodes"] {
        let page: corlith_http::inertia::Page = serde_json::from_value(json!({
            "component": component,
            "props": {
                "theme": { "tokens": "/theme-tokens/t/a.css", "stylesheets": [] },
                "page_styles": { "sheets": ["/design-styles/site/d.css"] },
            },
            "url": "/",
            "version": "",
        }))
        .expect("a page");
        let sheets = ThemeStyles.stylesheets(&page);
        assert!(
            !sheets
                .iter()
                .any(|sheet| sheet.starts_with("/design-styles/")),
            "{component}: {sheets:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Added by the second reviewer of this part
// ---------------------------------------------------------------------------------------------

/// An agent makes a link; somebody pauses the agent. Its token is refused from then on; is its link?
#[corlith_db::test]
async fn by3_a_link_made_by_an_agent_shows_nothing_while_the_agent_is_paused(db: Db) {
    use corlith_kernel::governance::agents;
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let operator = Actor::testing_operator();
    let draft = site.item("Draft", false, json!({})).await;
    let new = agents::NewAgent {
        name: "helper".into(),
        owner: site.ada.id,
        budgets: agents::Budgets::default(),
    };
    let agent = agents::create(ctx, &operator, new).await.expect("agent");
    let new = agents::NewAgentToken {
        name: "own".into(),
        scopes: EDITOR.map(str::to_owned).to_vec(),
        expires_in_days: None,
    };
    let token = agents::create_token(ctx, &operator, agent.id, new).await;
    let token = token.expect("token").token.expose().to_owned();
    let input = json!({ "type": "story", "id": draft.id });
    let made = call_tool(&site.app, &token, "content.share_preview", &input).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    let link = found(&made.json(), "address").expect("an address");
    assert!(site.shows(&link).await);
    agents::pause(ctx, &operator, agent.id)
        .await
        .expect("paused");
    let later = call_tool(&site.app, &token, "content.preview_links", &input).await;
    assert_ne!(later.status, StatusCode::OK, "the agent is paused");
    assert!(
        !site.shows(&link).await,
        "a paused agent's link still shows the item"
    );
}

/// An agent that is deleted leaves no link.
#[corlith_db::test]
async fn a_deleted_agents_link_ends(db: Db) {
    use corlith_kernel::governance::agents;
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let operator = Actor::testing_operator();
    let draft = site.item("Draft", false, json!({})).await;
    let new = agents::NewAgent {
        name: "helper".into(),
        owner: site.ada.id,
        budgets: agents::Budgets::default(),
    };
    let agent = agents::create(ctx, &operator, new).await.expect("agent");
    let new = agents::NewAgentToken {
        name: "own".into(),
        scopes: EDITOR.map(str::to_owned).to_vec(),
        expires_in_days: None,
    };
    let token = agents::create_token(ctx, &operator, agent.id, new).await;
    let token = token.expect("token").token.expose().to_owned();
    let input = json!({ "type": "story", "id": draft.id });
    let made = call_tool(&site.app, &token, "content.share_preview", &input).await;
    let link = found(&made.json(), "address").expect("an address");
    assert!(site.shows(&link).await);
    agents::delete(ctx, &operator, agent.id)
        .await
        .expect("deleted");
    assert!(!site.shows(&link).await);
}

/// A link is made while the item is being published: the check says "not public", the item is
/// published (which ends the links there are), then the link is written. It is a link to a later
/// draft nobody shared.
#[corlith_db::test]
async fn by5_a_link_made_while_the_item_is_published_shows_no_later_draft(db: Db) {
    if db.backend() == corlith_db::Backend::Sqlite {
        // One writer at a time: the lock this test holds would hold up the publication too. The
        // same moment is there between the check and the lock, but not for a test to stop at.
        return;
    }
    let site = Site::new(db).await;
    let ctx = site.ctx.clone();
    let draft = site.item("Draft", false, json!({})).await;
    let ada = ctx.access.principal_for(Some(site.ada.id)).await;
    let ada = ada.expect("ada");
    // Whoever else is recording something holds the lock `make` waits for after its check.
    let held = ctx.governance.lock().await.expect("lock");
    let making = {
        let (ctx, id) = (ctx.clone(), draft.id);
        let actor = Actor::unattended(site.ada.id);
        tokio::spawn(
            async move { share::make(&ctx, &ada, &actor, &name("content"), id, None).await },
        )
    };
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(!making.is_finished(), "it waits");
    let publish = async |title: &str, published: bool| {
        let root = ctx.access.principal_for(Some(site.root.id)).await;
        let stored = ctx.entities.get_raw(draft.id).await.expect("stored");
        let edit = EntityEdit {
            title: title.into(),
            published,
            fields: serde_json::Map::new(),
        };
        ctx.entity_access
            .update(&root.expect("root"), draft.id, stored.revision_id, edit)
            .await
            .expect("saved");
    };
    tokio::time::timeout(Duration::from_secs(5), publish("Out", true))
        .await
        .expect("saving does not wait for the lock");
    held.release().await.expect("released");
    let refused = making.await.expect("ends");
    let refused = refused.expect_err("public by now: there is nothing to share");
    assert!(
        matches!(refused, corlith_core::Error::Validation(_)),
        "{refused:?}"
    );
    publish("A later draft", false).await;
    assert_eq!(site.stored().await, 0, "a link shows a later draft");
}

/// The same for a translation whose original is published in that moment, which makes both public.
#[corlith_db::test]
async fn by5_the_original_published_meanwhile_counts_too(db: Db) {
    let backend = db.backend();
    let site = Site::new(db).await;
    let ctx = site.ctx.clone();
    let draft = site.item("Original", false, json!({})).await;
    let translated = site.item("Translation", false, json!({})).await;
    // As a published translation of a draft is stored.
    let as_translation = Query::update()
        .table("entities")
        .value("translation_of", draft.id)
        .value("language", "de")
        .value("status", true)
        .and_where(Expr::col("id").eq(translated.id))
        .to_owned();
    site.db.execute(&as_translation).await.expect("stored");
    let root = ctx.access.principal_for(Some(site.root.id)).await;
    let root = root.expect("root");
    // Until then there is something to share.
    let actor = Actor::unattended(site.root.id);
    let made = share::make(&ctx, &root, &actor, &name("content"), translated.id, None).await;
    assert!(site.shows(made.expect("made").address()).await);
    if backend == corlith_db::Backend::Sqlite {
        return;
    }
    let held = ctx.governance.lock().await.expect("lock");
    let making = {
        let (ctx, root, id) = (ctx.clone(), root.clone(), translated.id);
        let actor = Actor::unattended(site.root.id);
        tokio::spawn(
            async move { share::make(&ctx, &root, &actor, &name("content"), id, None).await },
        )
    };
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(!making.is_finished(), "it waits");
    let published = Query::update()
        .table("entities")
        .value("status", true)
        .and_where(Expr::col("id").eq(draft.id))
        .to_owned();
    site.db.execute(&published).await.expect("published");
    held.release().await.expect("released");
    let refused = making.await.expect("ends").expect_err("both are public");
    assert!(
        matches!(refused, corlith_core::Error::Validation(_)),
        "{refused:?}"
    );
    assert_eq!(site.stored().await, 1, "only the one made before");
}

/// The address a stranger names is text of the stranger's in the site's own message.
#[corlith_db::test]
async fn by4_a_stranger_writes_no_words_into_the_message(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    user(ctx, "alice", &[]).await;
    let words = "/Your-account-is-locked.Call-1-800-555-0199-now";
    let mut stranger = visitor(&app).await;
    for email in ["victim@example.com", "alice@example.com"] {
        post(
            &mut stranger,
            "/register",
            json!({ "email": email, "to": words }),
        )
        .await;
    }
    deliver(ctx).await;
    let mails = sent.sent();
    assert_eq!(mails.len(), 2);
    let with: Vec<&str> = mails
        .iter()
        .filter_map(|mail| mail.text.as_deref())
        .filter(|text| text.contains("Your-account-is-locked.Call-1-800-555-0199-now"))
        .collect();
    assert!(with.is_empty(), "{}", with.join("\n----\n"));
}

/// Where `client` goes when it signs in as `who` on the page `form`.
async fn goes_on_to(client: &mut TestClient, form: &str, who: &str, password: &str) -> String {
    let form = client.inertia_get(form).await.page();
    let body = json!({ "identifier": who, "password": password, "to": form.props["to"] });
    let signed_in = post(client, "/login", body).await;
    let went = signed_in.header("x-inertia-location");
    went.or(signed_in.location()).expect("goes on").to_owned()
}

/// The link in the only message to `address`, below the site.
fn link_to(sent: &MemoryTransport, address: &str, path: &str) -> String {
    let mail = sent.last_to(address).expect("a message");
    let text = mail.text.as_deref().expect("text body").to_owned();
    assert!(!text.contains("to=") && !text.contains("oauth"), "{text}");
    let start = format!("{BASE}{path}");
    let link = text
        .split_whitespace()
        .find(|word| word.starts_with(&start));
    link.expect("a link")[BASE.len()..].to_owned()
}

/// Whoever signs up on the way to another page goes on to it in the browser they signed up with, a
/// day later too; in another browser they go to the ordinary page. No mail carries the page.
#[corlith_db::test]
async fn by4_the_browser_that_signed_up_goes_on_to_its_page(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    user(ctx, "alice", &[]).await;
    let chosen = "/oauth/authorize?client_id=its-own&scope=openid+email";
    for (n, same_browser) in [true, false].into_iter().enumerate() {
        let email = format!("dana{n}@example.com");
        let mut client = visitor(&app).await;
        let asked = post(
            &mut client,
            "/register",
            json!({ "email": email, "to": chosen }),
        )
        .await;
        let cookie = asked
            .header_all("set-cookie")
            .into_iter()
            .find(|cookie| cookie.starts_with("corlith_session="))
            .expect("the session is renewed");
        let lasts = cookie
            .split("Max-Age=")
            .nth(1)
            .and_then(|rest| rest.split(';').next())
            .and_then(|seconds| seconds.trim().parse::<u32>().ok())
            .expect("it says how long");
        assert!(
            lasts > 27 * 3600,
            "as long as the link and an outage: {cookie}"
        );
        deliver(ctx).await;
        let link = link_to(&sent, &email, "/verify?token=");
        let mut other = visitor(&app).await;
        let reader = if same_browser {
            &mut client
        } else {
            &mut other
        };
        let page = reader.inertia_get(&link).await.page();
        assert!(page.props.get("to").is_none(), "{:?}", page.props);
        let token = page.props["token"].as_str().expect("a token").to_owned();
        let name = format!("dana{n}");
        let done = post(
            reader,
            "/verify",
            json!({
                "token": token, "username": name,
                "password": NEW_PASSWORD, "password_confirmation": NEW_PASSWORD,
                "to": "/planted",
            }),
        )
        .await;
        assert_redirect(&done, 302, "/login");
        let went = goes_on_to(reader, "/login", &name, NEW_PASSWORD).await;
        assert_eq!(went, if same_browser { chosen } else { "/" });

        // The same for whoever has an account already, and is told so.
        let mut client = visitor(&app).await;
        let body = json!({ "email": "alice@example.com", "to": chosen });
        post(&mut client, "/register", body).await;
        deliver(ctx).await;
        let link = link_to(&sent, "alice@example.com", "/login");
        assert_eq!(link, "/login");
        let mut other = visitor(&app).await;
        let reader = if same_browser {
            &mut client
        } else {
            &mut other
        };
        let went = goes_on_to(reader, &link, "alice", PASSWORD).await;
        assert_eq!(went, if same_browser { chosen } else { "/" });
    }
}

/// Held: a `to` that is no page of this site is on no mailed link.
#[corlith_db::test]
async fn no_mailed_link_goes_on_to_another_site(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    let mut stranger = visitor(&app).await;
    let bad = [
        "//evil.example",
        "/\\evil.example",
        "https://evil.example",
        "\\/evil.example",
        "/\t/evil.example",
        "evil.example",
        "javascript:alert(1)",
        " //evil.example",
        "",
    ];
    for (n, to) in bad.iter().enumerate() {
        let email = format!("v{n}@example.com");
        post(
            &mut stranger,
            "/register",
            json!({ "email": email, "to": to }),
        )
        .await;
        deliver(ctx).await;
        let page = stranger
            .inertia_get(&format!(
                "/register?to={}",
                to.replace('\t', "%09").replace(' ', "%20")
            ))
            .await;
        if page.status == StatusCode::OK {
            assert_eq!(page.page().props["to"], Value::Null, "{to}");
        }
    }
    assert!(!sent.sent().is_empty());
    for mail in sent.sent() {
        let text = mail.text.as_deref().expect("text");
        assert!(!text.contains("to="), "{text}");
    }
}

/// A pending account that an earlier version made with the choice of whoever typed the address, and
/// that an administrator makes active: nobody who holds the address asked for update mail.
#[corlith_db::test]
async fn an_old_choice_does_not_survive_an_administrators_activation(db: Db) {
    let (app, _) = app_with_mail(db.clone()).await;
    let ctx = app.context();
    let mut stranger = visitor(&app).await;
    post(
        &mut stranger,
        "/register",
        json!({ "email": "victim@example.com" }),
    )
    .await;
    deliver(ctx).await;
    let old = Query::update()
        .table("users")
        .value("updates_opt_in", true)
        .to_owned();
    db.execute(&old).await.expect("as before");
    let victim = ctx.users.find_by_email("victim@example.com").await;
    let victim = victim.expect("reads").expect("pending");
    let operator = Actor::testing_operator();
    let status = corlith_auth::UserStatus::Active;
    corlith_kernel::governance::set_user_status(ctx, &operator, victim.id, status)
        .await
        .expect("active");
    assert!(!ctx.users.updates_opt_in(victim.id).await.expect("reads"));
}

/// A private picture is served below the link and nowhere else: no signed address of it, or of a
/// smaller copy, is on the page, for that one would work when the link has ended.
#[corlith_db::test]
async fn a_private_picture_has_no_address_that_outlives_the_link(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let photo = Subtype::new(name("content"), name("photo"), "Photo")
        .with_field(FieldDefinition::new(name("cover"), "Cover", name("image")));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), photo)
        .await
        .expect("subtype");
    let root = ctx.access.principal_for(Some(site.root.id)).await;
    let root = root.expect("root");
    let upload = NewUpload {
        filename: "secret.png".into(),
        declared_type: None,
        visibility: Visibility::Private,
    };
    let actor = Actor::unattended(site.root.id);
    let stored = ctx
        .media
        .upload(ctx, &root, &actor, None, upload, png().as_slice())
        .await;
    let stored = stored.expect("uploads");
    let fields = json!({ "cover": { "file_id": stored.id, "alt": "A plan" } });
    let Value::Object(fields) = fields else {
        panic!()
    };
    let edit = EntityEdit {
        title: "Photo".into(),
        published: false,
        fields,
    };
    let draft = ctx
        .entity_access
        .create(&root, name("content"), name("photo"), edit)
        .await
        .expect("item");
    let mut admin = login(&site.app, "root").await;
    let address = site.link(&mut admin, draft.id, 7).await;
    let mut visitor = TestClient::new(site.app.router());
    let page = visitor.inertia_get(local(&address)).await.page();
    let view = &page.props["media"][stored.id.to_string()];
    assert!(
        view["url"]
            .as_str()
            .expect("url")
            .starts_with("/shared-preview/item/files/")
    );
    assert_eq!(view["renditions"], json!({}), "{view}");
    let all = json!(page.props).to_string();
    assert!(
        !all.contains("signature=") && !all.contains("expires="),
        "{all}"
    );
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffff_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&u32::try_from(data.len()).expect("small").to_be_bytes());
    let mut typed = kind.to_vec();
    typed.extend_from_slice(data);
    out.extend_from_slice(&typed);
    out.extend_from_slice(&crc32(&typed).to_be_bytes());
}

/// A grey RGB PNG of 900 × 700.
fn png() -> Vec<u8> {
    use std::io::Write;
    let mut raw = Vec::new();
    for _ in 0..700 {
        raw.push(0);
        raw.extend(std::iter::repeat_n(0x80_u8, 2700));
    }
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    zlib.write_all(&raw).expect("compressed");
    let idat = zlib.finish().expect("compressed");
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&900_u32.to_be_bytes());
    ihdr.extend_from_slice(&700_u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}

// ---------------------------------------------------------------------------------------------
// The reading of these fixes: CA1 to CA5
// ---------------------------------------------------------------------------------------------

fn operator() -> Actor {
    Actor::testing_operator()
}

async fn set_roles(site: &Site, roles: &[&str]) -> corlith_core::Result<User> {
    let change = governance::UserChange {
        username: "ada".into(),
        email: "ada@example.com".into(),
        password: None,
        status: UserStatus::Active,
        roles: roles.iter().map(|role| (*role).to_owned()).collect(),
    };
    governance::update_user(&site.ctx, &operator(), site.ada.id, change, &[]).await
}

/// Ways to take the right away and give it back that the fix's own tests leave out.
#[corlith_db::test]
async fn by1_other_ways_there_and_back(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;

    // The role deleted, and made anew under its name with the same grants.
    let link = site.link(&mut ada, draft.id, 7).await;
    governance::delete_role(ctx, &operator(), "sharer", &[])
        .await
        .expect("deleted");
    let new = NewRole {
        name: "sharer".into(),
        label: "Sharer".into(),
        ..NewRole::default()
    };
    let grants = EDITOR.map(str::to_owned).to_vec();
    governance::create_role_with_grants(ctx, &operator(), new, grants, true)
        .await
        .expect("made");
    set_roles(&site, &["sharer"]).await.expect("given");
    assert!(!site.shows(&link).await, "role deleted and made anew");

    // The administrator flag of a role.
    let boss = NewRole {
        name: "boss".into(),
        label: "Boss".into(),
        is_admin: true,
        ..NewRole::default()
    };
    governance::create_role(ctx, &operator(), boss)
        .await
        .expect("made");
    set_roles(&site, &["boss"]).await.expect("given");
    let mut ada = login(&site.app, "ada").await;
    let link = site.link(&mut ada, draft.id, 7).await;
    for is_admin in [false, true] {
        let flag = RoleUpdate {
            is_admin: Some(is_admin),
            ..RoleUpdate::default()
        };
        governance::update_role(ctx, &operator(), "boss", flag)
            .await
            .expect("changed");
    }
    assert!(!site.shows(&link).await, "administrator flag");

    // Two-step sign-in asked for by a role of the maker, and not any more.
    set_roles(&site, &["sharer"]).await.expect("given");
    let mut ada = login(&site.app, "ada").await;
    let link = site.link(&mut ada, draft.id, 7).await;
    for wanted in [true, false] {
        governance::update_role_with(
            ctx,
            &operator(),
            "sharer",
            RoleUpdate::default(),
            Some(wanted),
        )
        .await
        .expect("changed");
    }
    assert!(!site.shows(&link).await, "two-step rule");
    assert_eq!(site.stored().await, 0);
}

/// Making a link and losing the permission at the same moment, ten times: no link is left.
#[corlith_db::test]
async fn by3_making_a_link_while_the_right_goes(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    for round in 0..10_u64 {
        set_roles(&site, &["sharer"]).await.expect("given");
        let ada = site
            .ctx
            .access
            .principal_for(Some(site.ada.id))
            .await
            .expect("ada");
        let making = {
            let (ctx, id, ada_id) = (site.ctx.clone(), draft.id, site.ada.id);
            tokio::spawn(async move {
                let actor = Actor::unattended(ada_id);
                share::make(&ctx, &ada, &actor, &name("content"), id, None)
                    .await
                    .map(drop)
            })
        };
        let taking = async {
            tokio::time::sleep(Duration::from_millis(round * 6)).await;
            set_roles(&site, &[]).await
        };
        let (made, taken) = tokio::join!(making, taking);
        taken.expect("taken");
        // Made or refused, whichever came first.
        drop(made.expect("ends"));
        assert_eq!(site.stored().await, 0, "a link outlived the right");
    }
}

/// The owner finds a session they do not know and ends that one, on the page of their own sessions,
/// or an administrator does: the links made in it end with it, and no others.
#[corlith_db::test]
async fn ca1_ending_a_session_ends_the_links_made_in_it(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    let own = site.link(&mut ada, draft.id, 7).await;
    let mut root = login(&site.app, "root").await;
    let other = site.link(&mut root, draft.id, 7).await;

    let mut intruder = login(&site.app, "ada").await;
    let link = site.link(&mut intruder, draft.id, 7).await;
    let others = async |ada: &mut TestClient| {
        let page = ada.inertia_get("/account/security").await.page();
        let others = page.props["sessions"]["others"].as_array().expect("others");
        assert_eq!(others.len(), 1, "{others:?}");
        others[0]["key"].as_str().expect("key").to_owned()
    };
    let body = json!({ "session": others(&mut ada).await, "password": PASSWORD });
    let done = post(&mut ada, "/account/security/sessions", body).await;
    assert_redirect(&done, 302, "/account/security");
    let shut = intruder.inertia_get("/admin/account/security").await;
    assert_ne!(shut.status, StatusCode::OK, "the session is over");
    assert_eq!(site.stored().await, 2, "gone with the session itself");
    assert!(!site.shows(&link).await);

    let mut intruder = login(&site.app, "ada").await;
    let link = site.link(&mut intruder, draft.id, 7).await;
    let key = others(&mut ada).await;
    governance::accounts::end_sessions(ctx, &operator(), site.ada.id, Some(&key))
        .await
        .expect("ended");
    assert_eq!(site.stored().await, 2, "gone with the session itself");
    assert!(!site.shows(&link).await);
    assert!(site.shows(&own).await && site.shows(&other).await);
}

/// A request that was let in before its session was ended makes no link after it.
#[corlith_db::test]
async fn ca1_a_session_that_was_ended_makes_no_link(db: Db) {
    use corlith_kernel::governance::{Origin, Source};
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    login(&site.app, "ada").await;
    let page = ada.inertia_get("/account/security").await.page();
    let key = page.props["sessions"]["others"][0]["key"]
        .as_str()
        .expect("key")
        .to_owned();
    let epoch = ctx.users.credential_epoch(site.ada.id).await;
    let origin = Origin::testing_session(epoch.expect("epoch")).testing_stored_session(&key);
    let principal = ctx.access.principal_for(Some(site.ada.id)).await;
    let principal = principal.expect("ada");
    let let_in = Actor::for_request(&principal, origin, Source::Admin);
    let content = name("content");
    share::make(ctx, &principal, &let_in, &content, draft.id, None)
        .await
        .expect("made");
    governance::accounts::end_sessions(ctx, &operator(), site.ada.id, Some(&key))
        .await
        .expect("ended");
    let late = share::make(ctx, &principal, &let_in, &content, draft.id, None).await;
    assert!(
        matches!(late, Err(corlith_core::Error::AccessDenied(_))),
        "{late:?}"
    );
    assert_eq!(site.stored().await, 0);
}

/// Whoever signs out takes nothing back: a link they sent goes on working.
#[corlith_db::test]
async fn ca1_signing_out_keeps_the_links(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    let link = site.link(&mut ada, draft.id, 7).await;
    let out = post(&mut ada, "/logout", json!({})).await;
    assert!(out.status.is_redirection(), "{}", out.status);
    let shut = ada.inertia_get("/admin/account/security").await;
    assert_ne!(shut.status, StatusCode::OK, "signed out");
    // Another change of the account's makes the rule look at the link.
    set_roles(&site, &["sharer"]).await.expect("saved");
    share::prune(&site.ctx).await.expect("prunes");
    assert!(site.shows(&link).await);
}

/// Let the minute pass after which the editorial module's job looks at what is due, and nothing
/// else: the hourly job would look at every link.
async fn a_minute_later(site: &Site) {
    let jobs = site.ctx.jobs.jobs();
    // The first look only sets the times.
    jobs.run_schedules().await.expect("scheduled");
    let at = |hours| {
        corlith_db::Timestamp::saturating(chrono::Utc::now() + chrono::TimeDelta::hours(hours))
    };
    let next = |time| {
        Query::update()
            .table("job_schedules")
            .value("next_at", time)
            .to_owned()
    };
    // The others wait, also when the clock passes a full minute or hour just now.
    site.db.execute(&next(at(24))).await.expect("put off");
    let due = next(at(-1))
        .and_where(Expr::col("name").like("%editorial.publish_due"))
        .to_owned();
    assert_eq!(site.db.execute(&due).await.expect("due"), 1);
    assert_eq!(jobs.run_schedules().await.expect("runs"), 1);
    deliver(&site.ctx).await;
}

async fn rename(site: &Site, from: &str, to: &str) {
    let sql = match site.db.backend() {
        corlith_db::Backend::MySql | corlith_db::Backend::MariaDb => {
            format!("RENAME TABLE {from} TO {to}")
        }
        _ => format!("ALTER TABLE {from} RENAME TO {to}"),
    };
    corlith_db::testing::execute_raw(&site.db, &sql)
        .await
        .expect("renamed");
}

/// What follows a change of authority must not be able to refuse it: a revocation goes through
/// whatever state the links' table is in, all of it, and the links end later, also when the right
/// has come back meanwhile.
#[corlith_db::test]
async fn ca2_an_account_is_blocked_though_the_links_are_in_trouble(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    site.link(&mut ada, draft.id, 7).await;
    rename(&site, LINKS, "links_away").await;
    governance::set_user_status(ctx, &operator(), site.ada.id, UserStatus::Blocked)
        .await
        .expect("the account is blocked");
    governance::set_password(ctx, &operator(), site.ada.id, NEW_PASSWORD)
        .await
        .expect("the password is set");
    set_roles(&site, &[]).await.expect("the role is taken");
    let status = ctx.users.get(site.ada.id).await.expect("ada").status;
    assert_eq!(status, UserStatus::Active, "as the last change says");
    rename(&site, "links_away", LINKS).await;
    assert_eq!(site.stored().await, 1);
    a_minute_later(&site).await;
    assert_eq!(site.stored().await, 0, "ended later");
}

/// A link that somebody else is writing is not waited for while the gate is held, and does not
/// refuse the change. That one ends within the minute, though its maker has the right again.
#[corlith_db::test]
async fn ca2_a_link_that_is_held_is_ended_later(db: Db) {
    let site = Site::new(db).await;
    if site.db.backend() == corlith_db::Backend::Sqlite {
        // One writer at a time: the gate itself waits there.
        return;
    }
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    let (_, link) = token_link(&site, draft.id, None).await;
    let mut held = site.db.begin_write().await.expect("begins");
    held.execute(
        &Query::update()
            .table(LINKS)
            .value("first_used_at", corlith_db::Timestamp::now())
            .to_owned(),
    )
    .await
    .expect("held");
    let grant = async |held: Vec<&str>| {
        let held: Vec<String> = held.into_iter().map(str::to_owned).collect();
        let grants = [("sharer".to_owned(), held)].into();
        governance::save_grants(ctx, &operator(), grants, true, &[])
            .await
            .expect("granted");
    };
    let mut without = EDITOR.to_vec();
    without.retain(|one| *one != PUBLISHING_SHARE_PREVIEWS);
    let begun = std::time::Instant::now();
    grant(without).await;
    assert!(
        begun.elapsed() < Duration::from_secs(15),
        "{:?}",
        begun.elapsed()
    );
    held.rollback().await.expect("let go");
    grant(EDITOR.to_vec()).await;
    assert_eq!(site.stored().await, 1);
    a_minute_later(&site).await;
    assert_eq!(site.stored().await, 0);
    assert!(!site.shows(&link).await);
}

/// Which session was ended is noted with what is left: its links end also when the store of the
/// sessions has forgotten by then that it was ended.
#[corlith_db::test]
async fn ca2_the_links_of_an_ended_session_end_later(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    let own = site.link(&mut ada, draft.id, 7).await;
    let mut intruder = login(&site.app, "ada").await;
    site.link(&mut intruder, draft.id, 7).await;
    let page = ada.inertia_get("/account/security").await.page();
    let key = page.props["sessions"]["others"][0]["key"]
        .as_str()
        .expect("key")
        .to_owned();
    rename(&site, LINKS, "links_away").await;
    governance::accounts::end_sessions(ctx, &operator(), site.ada.id, Some(&key))
        .await
        .expect("ended");
    rename(&site, "links_away", LINKS).await;
    let sessions: corlith_db::sea_query::TableRef = match site.db.backend() {
        corlith_db::Backend::Postgres => ("tower_sessions", "session").into(),
        _ => corlith_http::session::SESSION_TABLE.into(),
    };
    let forget = Query::delete().from_table(sessions).to_owned();
    site.db.execute(&forget).await.expect("forgotten");
    a_minute_later(&site).await;
    assert_eq!(site.stored().await, 1);
    assert!(site.shows(&own).await);
}

/// Somebody who writes a link and then wants what the change of authority holds: MySQL and MariaDB
/// end a deadlock by undoing one of the two altogether, the one that wrote less. It is not the
/// change, since that never waits for a link.
#[corlith_db::test]
async fn ca2_no_deadlock_over_a_link_undoes_the_change(db: Db) {
    let site = Site::new(db).await;
    if site.db.backend() == corlith_db::Backend::Sqlite {
        // One writer at a time.
        return;
    }
    let draft = site.item("Draft", false, json!({})).await;
    token_link(&site, draft.id, None).await;
    let mut other = site.db.begin_write().await.expect("begins");
    for second in 0..200 {
        let at = chrono::Utc::now() + chrono::TimeDelta::seconds(second);
        let write = Query::update()
            .table(LINKS)
            .value("first_used_at", corlith_db::Timestamp::saturating(at))
            .to_owned();
        other.execute(&write).await.expect("held");
    }
    let taking = {
        let ctx = site.ctx.clone();
        tokio::spawn(async move {
            let mut without = EDITOR.map(str::to_owned).to_vec();
            without.retain(|one| one != PUBLISHING_SHARE_PREVIEWS);
            let grants = [("sharer".to_owned(), without)].into();
            governance::save_grants(&ctx, &operator(), grants, true, &[]).await
        })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    let write = Query::delete()
        .from_table("role_permissions")
        .and_where(Expr::col("role").eq("sharer"))
        .to_owned();
    let wrote = other.execute(&write).await;
    drop(other);
    taking.await.expect("ends").expect("the right is taken");
    wrote.expect("the other one waited for its turn");
}

/// The role `sharer`, lent to ada for an hour.
async fn lend(site: &Site) {
    let loan = RoleLoan {
        user_id: site.ada.id,
        role: "sharer".into(),
        given_by: "plugin:lender".into(),
        ends_at: chrono::Utc::now() + chrono::TimeDelta::hours(1),
    };
    site.ctx
        .users
        .lend_role(&corlith_auth::testing::authorized(), &loan)
        .await
        .expect("lent");
}

/// The time of every loan is over.
async fn run_out(site: &Site) {
    let over = corlith_db::Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::hours(1));
    let ends = Query::update()
        .table("role_loans")
        .value("ends_at", over)
        .to_owned();
    site.db.execute(&ends).await.expect("over");
}

/// A link of ada's to `item`, made with no session.
async fn shared_by_ada(site: &Site, item: Uuid) -> String {
    let ada = site.ctx.access.principal_for(Some(site.ada.id)).await;
    let (ada, actor) = (ada.expect("ada"), Actor::unattended(site.ada.id));
    share::make(&site.ctx, &ada, &actor, &name("content"), item, None)
        .await
        .expect("made")
        .address()
        .to_owned()
}

/// A role that a plugin lent and that ran out by the clock: its links end when the loan is
/// settled, though the role itself could not share when it was lent and everybody can now.
#[corlith_db::test]
async fn info_a_loan_that_ran_out_ends_its_links(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    set_roles(&site, &[]).await.expect("taken");
    lend(&site).await;
    shared_by_ada(&site, draft.id).await;
    run_out(&site).await;
    assert_eq!(site.stored().await, 1);
    corlith_kernel::plugin_mail_jobs::each_minute(ctx)
        .await
        .expect("settled");
    assert_eq!(site.stored().await, 0, "gone with the loan");
}

/// How long a change of another account takes with links made with many tokens.
#[corlith_db::test]
async fn ca3_cost_of_a_change_by_the_tokens_links_were_made_with(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let bob = user(&site.ctx, "bob", &[]).await;
    let change = async |site: &Site| {
        let begun = std::time::Instant::now();
        let who = operator();
        let work = governance::set_user_status(&site.ctx, &who, bob.id, UserStatus::Blocked);
        let (blocked, statements) = corlith_db::testing::count(Box::pin(work)).await;
        blocked.expect("changed");
        let took = begun.elapsed();
        governance::set_user_status(&site.ctx, &operator(), bob.id, UserStatus::Active)
            .await
            .expect("changed");
        (statements, took)
    };
    change(&site).await;
    let mut taken = vec![(0, change(&site).await)];
    let epoch = site
        .ctx
        .users
        .credential_epoch(site.ada.id)
        .await
        .expect("epoch");
    let eve = user(&site.ctx, "eve", &["sharer"]).await;
    let eves = site
        .ctx
        .users
        .credential_epoch(eve.id)
        .await
        .expect("epoch");
    for n in 1..=100_u32 {
        // At most fifty tokens an account.
        let (owner, epoch) = if n <= 50 {
            (site.ada.id, epoch)
        } else {
            (eve.id, eves)
        };
        let new = NewToken {
            owner,
            name: format!("t{n}"),
            scopes: Some(EDITOR.map(str::to_owned).to_vec()),
            expires_in_days: None,
        };
        let token = api_tokens::create(&site.ctx, &operator(), new)
            .await
            .expect("token");
        let now = corlith_db::Timestamp::now();
        let until =
            corlith_db::Timestamp::from_datetime(chrono::Utc::now() + chrono::TimeDelta::days(1));
        let row = Query::insert()
            .into_table(LINKS)
            .columns([
                "id",
                "digest",
                "item",
                "made_by",
                "maker_epoch",
                "made_with",
                "made_at",
                "until",
            ])
            .values([
                Uuid::now_v7().into(),
                format!("{n:064}").into(),
                draft.id.into(),
                owner.into(),
                epoch.into(),
                token.record.id.into(),
                now.into(),
                until.expect("time").into(),
            ])
            .expect("row")
            .to_owned();
        site.db.execute(&row).await.expect("stored");
        if n == 50 || n == 100 {
            taken.push((n, change(&site).await));
        }
    }
    let (without, with) = (taken[0].1.0, taken[2].1.0);
    assert!(
        with <= without + 1,
        "blocking another account takes {with} statements under the gate instead of {without}"
    );
    // A role is anybody's: a few more statements for all the tokens together.
    let grants = [("sharer".to_owned(), EDITOR.map(str::to_owned).to_vec())].into();
    let who = operator();
    let work = governance::save_grants(&site.ctx, &who, grants, true, &[]);
    let (saved, all) = corlith_db::testing::count(Box::pin(work)).await;
    saved.expect("saved");
    assert!(all < 100, "saving grants takes {all} statements");
    assert_eq!(site.stored().await, 100, "nobody lost anything");
}

/// A token revoked and an agent deleted take their own links with them and leave the others, and
/// nobody looks at a link whose time is over: the hourly job deletes it.
#[corlith_db::test]
async fn ca3_a_change_ends_the_links_of_whom_it_names(db: Db) {
    use corlith_kernel::governance::agents;
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    let own = site.link(&mut ada, draft.id, 7).await;
    let (agent, _) = agent_link(&site, draft.id, "helper").await;
    token_link(&site, draft.id, None).await;
    assert_eq!(site.stored().await, 3);

    let tokens = Query::select()
        .column("id")
        .from(api_tokens::TOKENS_TABLE)
        .and_where(Expr::col("agent_id").is_null())
        .to_owned();
    let (token,): (Uuid,) = site.db.fetch_one(&tokens).await.expect("the token");
    api_tokens::revoke(ctx, &operator(), token)
        .await
        .expect("revoked");
    assert_eq!(site.stored().await, 2);
    agents::delete(ctx, &operator(), agent)
        .await
        .expect("deleted");
    assert_eq!(site.stored().await, 1);
    assert!(site.shows(&own).await);

    let over = corlith_db::Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::hours(1));
    let ends = Query::update().table(LINKS).value("until", over).to_owned();
    site.db.execute(&ends).await.expect("over");
    governance::set_user_status(ctx, &operator(), site.ada.id, UserStatus::Blocked)
        .await
        .expect("blocked");
    assert_eq!(site.stored().await, 0, "whatever its time (CB5)");
}

/// An administrator gives a confirmed account another address: the choice of update mail its
/// holder made for the old one is not the new one's.
#[corlith_db::test]
async fn ca4_a_choice_does_not_move_to_an_address_nobody_confirmed(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let confirmed = Query::update()
        .table("users")
        .value("email_verified_at", corlith_db::Timestamp::now())
        .and_where(Expr::col("id").eq(site.ada.id))
        .to_owned();
    site.db.execute(&confirmed).await.expect("confirmed");
    ctx.users
        .choose_updates(site.ada.id, true)
        .await
        .expect("chosen");
    let change = governance::UserChange {
        username: "ada".into(),
        email: "stranger@example.org".into(),
        password: None,
        status: UserStatus::Active,
        roles: ["sharer".to_owned()].into(),
    };
    governance::update_user(ctx, &operator(), site.ada.id, change, &[])
        .await
        .expect("changed");
    assert_eq!(
        ctx.users
            .email_verified_at(site.ada.id)
            .await
            .expect("reads"),
        None
    );
    assert!(
        !ctx.users.updates_opt_in(site.ada.id).await.expect("reads"),
        "update mail is wanted at an address nobody confirmed"
    );
}

/// A link to a translation made while its original is deleted: neither may fail for a lock.
#[corlith_db::test]
async fn ca5_a_link_to_a_translation_while_its_original_goes(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx.clone();
    let root = ctx
        .access
        .principal_for(Some(site.root.id))
        .await
        .expect("root");
    let mut failed = Vec::new();
    for round in 0..10_u64 {
        let original = site.item("Original", false, json!({})).await;
        let translated = site.item("Translation", false, json!({})).await;
        let as_translation = Query::update()
            .table("entities")
            .value("translation_of", original.id)
            .value("language", "de")
            .and_where(Expr::col("id").eq(translated.id))
            .to_owned();
        site.db.execute(&as_translation).await.expect("stored");
        let making = {
            let (ctx, root, id) = (ctx.clone(), root.clone(), translated.id);
            let actor = Actor::unattended(site.root.id);
            tokio::spawn(async move {
                share::make(&ctx, &root, &actor, &name("content"), id, None)
                    .await
                    .map(drop)
            })
        };
        let deleting = {
            let (ctx, root) = (ctx.clone(), root.clone());
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(round * 2)).await;
                ctx.entity_access.delete(&root, original.id).await.map(drop)
            })
        };
        let (made, deleted) = tokio::join!(making, deleting);
        for (what, result) in [
            ("make", made.expect("ends")),
            ("delete", deleted.expect("ends")),
        ] {
            if let Err(error) = result
                && !matches!(error, corlith_core::Error::NotFound(_))
            {
                failed.push(format!("{round} {what}: {error:?}"));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

/// Seconds the session cookie of `answer` lasts, if it sets one.
fn lasts(answer: &TestResponse) -> Option<i64> {
    let cookies = answer.header_all("set-cookie");
    let cookie = cookies
        .into_iter()
        .find(|cookie| cookie.starts_with("corlith_session="))?;
    cookie
        .split("Max-Age=")
        .nth(1)?
        .split(';')
        .next()?
        .trim()
        .parse()
        .ok()
}

/// The longer session: only for a sign-up with a page, over once somebody signs in, by a password
/// and by a second visit, and the page is used once.
#[corlith_db::test]
async fn by4_the_longer_session_and_the_page_are_used_once(db: Db) {
    let (app, _) = app_with_mail(db).await;
    let ctx = app.context();
    user(ctx, "bob", &[]).await;
    user(ctx, "carol", &[]).await;
    let hours = 3600;
    // Without a page: the usual time.
    let mut plain = visitor(&app).await;
    let asked = post(&mut plain, "/register", json!({ "email": "p@example.com" })).await;
    assert!(
        lasts(&asked).is_none_or(|time| time < 3 * hours),
        "{:?}",
        lasts(&asked)
    );
    // Another site's page: none.
    let asked = post(
        &mut plain,
        "/register",
        json!({ "email": "q@example.com", "to": "//evil.example" }),
    )
    .await;
    assert!(
        lasts(&asked).is_none_or(|time| time < 3 * hours),
        "{:?}",
        lasts(&asked)
    );
    // A refused address: neither page nor time.
    let asked = post(
        &mut plain,
        "/register",
        json!({ "email": "no address", "to": "/x" }),
    )
    .await;
    assert!(
        lasts(&asked).is_none_or(|time| time < 3 * hours),
        "{:?}",
        lasts(&asked)
    );

    let mut client = visitor(&app).await;
    let asked = post(
        &mut client,
        "/register",
        json!({ "email": "r@example.com", "to": "/x" }),
    )
    .await;
    assert!(lasts(&asked).is_some_and(|time| time > 27 * hours));
    let body = json!({ "identifier": "bob", "password": PASSWORD });
    let signed_in = post(&mut client, "/login", body.clone()).await;
    assert_eq!(signed_in.location(), Some("/x"));
    let time = lasts(&signed_in).expect("a new session");
    assert!(
        time < 3 * hours,
        "the longer session survives signing in: {time}"
    );
    // Signed in, with a page: not lengthened.
    let again = post(
        &mut client,
        "/register",
        json!({ "email": "s@example.com", "to": "/y" }),
    )
    .await;
    assert!(
        lasts(&again).is_none_or(|time| time < 3 * hours),
        "{:?}",
        lasts(&again)
    );
    // Signed out: nothing is left for whoever comes next.
    let out = post(&mut client, "/logout", json!({})).await;
    assert!(
        lasts(&out).is_none_or(|time| time < 3 * hours),
        "{:?}",
        lasts(&out)
    );
    client.get("/login").await;
    let next = post(
        &mut client,
        "/login",
        json!({ "identifier": "carol", "password": PASSWORD }),
    )
    .await;
    assert_eq!(
        next.location(),
        Some("/"),
        "the page of the one before is left"
    );
}

/// Whoever deletes an original locks it before its translation (by id), and so does making a link
/// to the translation. The test is the deletion, stopped between the two.
#[corlith_db::test]
async fn ca5_a_link_waits_for_the_original_before_it_holds_the_translation(db: Db) {
    if db.backend() == corlith_db::Backend::Sqlite {
        return;
    }
    let site = Site::new(db).await;
    let ctx = site.ctx.clone();
    let root = ctx.access.principal_for(Some(site.root.id)).await;
    let root = root.expect("root");
    let original = site.item("Original", false, json!({})).await;
    let translated = site.item("Translation", false, json!({})).await;
    let as_translation = Query::update()
        .table("entities")
        .value("translation_of", original.id)
        .value("language", "de")
        .and_where(Expr::col("id").eq(translated.id))
        .to_owned();
    site.db.execute(&as_translation).await.expect("stored");
    let lock = |id: Uuid| {
        Query::select()
            .column("id")
            .from("entities")
            .and_where(Expr::col("id").eq(id))
            .lock_exclusive()
            .to_owned()
    };
    let mut tx = site.db.begin_write().await.expect("begins");
    let _: Vec<(Uuid,)> = tx.fetch_all(&lock(original.id)).await.expect("locked");
    let making = {
        let (ctx, actor, id) = (ctx.clone(), Actor::unattended(site.root.id), translated.id);
        tokio::spawn(async move {
            let made = share::make(&ctx, &root, &actor, &name("content"), id, None).await;
            made.map(drop)
        })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    let second: corlith_core::Result<Vec<(Uuid,)>> = tx.fetch_all(&lock(translated.id)).await;
    drop(tx);
    let made = making.await.expect("ends");
    second.expect("a deletion gets both rows");
    made.expect("a link is made once they are free");
}

// ---------------------------------------------------------------------------------------------
// Eighty-fifth review
// ---------------------------------------------------------------------------------------------

async fn grant_sharer(site: &Site, with: bool) {
    let mut held = EDITOR.map(str::to_owned).to_vec();
    held.retain(|one| with || one != PUBLISHING_SHARE_PREVIEWS);
    governance::save_grants(
        &site.ctx,
        &operator(),
        [("sharer".to_owned(), held)].into(),
        true,
        &[],
    )
    .await
    .expect("granted");
}

/// The links cannot be read when an account loses its right, and it has the right back before the job
/// looks: whom the change named is noted with what is left, so the link ends all the same.
#[corlith_db::test]
async fn cb2_a_role_lent_again_before_the_job_revives_no_link(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    set_roles(&site, &[]).await.expect("taken");
    lend(&site).await;
    let link = shared_by_ada(&site, draft.id).await;
    rename(&site, LINKS, "links_away").await;
    run_out(&site).await;
    corlith_kernel::plugin_mail_jobs::each_minute(ctx)
        .await
        .expect("settled");
    rename(&site, "links_away", LINKS).await;
    lend(&site).await;
    assert!(site.shows(&link).await, "nobody looked at it yet");
    a_minute_later(&site).await;
    assert_eq!(site.stored().await, 0, "the link outlived the right");
    assert!(!site.shows(&link).await);
}

/// The same for an agent that is paused, by itself or with all of them. A link it makes once it goes
/// on is not of those that end.
#[corlith_db::test]
async fn cb2_an_agent_paused_and_resumed_before_the_job_has_no_link(db: Db) {
    use corlith_kernel::governance::agents;
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    let own = site.link(&mut ada, draft.id, 7).await;
    for all in [false, true] {
        let called = if all { "second" } else { "helper" };
        let (agent, link) = agent_link(&site, draft.id, called).await;
        rename(&site, LINKS, "links_away").await;
        if all {
            agents::pause_all(ctx, &operator()).await.expect("paused");
        } else {
            agents::pause(ctx, &operator(), agent)
                .await
                .expect("paused");
        }
        rename(&site, "links_away", LINKS).await;
        if all {
            agents::resume_all(ctx, &operator()).await.expect("resumed");
        } else {
            agents::resume(ctx, &operator(), agent)
                .await
                .expect("resumed");
        }
        site.clock.advance(Duration::from_secs(1));
        let (_, later) = agent_link(&site, draft.id, &format!("{called}_later")).await;
        a_minute_later(&site).await;
        assert!(!site.shows(&link).await, "the link outlived the pause");
        assert!(site.shows(&later).await, "made after the pause");
        assert!(site.shows(&own).await, "nothing was taken from its maker");
    }
}

/// A change that names nobody (a role's permissions) is about everybody. When its links are left for
/// the job, the job asks who stands then: it ends no link of anybody else, and one whose maker has
/// the right again by then goes on. The documents say so.
#[corlith_db::test]
async fn cb2_what_a_change_for_everybody_leaves_is_asked_a_minute_later(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let mut root = login(&site.app, "root").await;
    let other = site.link(&mut root, draft.id, 7).await;
    let mut ada = login(&site.app, "ada").await;
    let link = site.link(&mut ada, draft.id, 7).await;
    for back in [true, false] {
        rename(&site, LINKS, "links_away").await;
        grant_sharer(&site, false).await;
        rename(&site, "links_away", LINKS).await;
        if back {
            grant_sharer(&site, true).await;
        }
        a_minute_later(&site).await;
        assert_eq!(site.shows(&link).await, back);
        assert!(site.shows(&other).await);
    }
    assert_eq!(site.stored().await, 1);
}

/// Another connection wants to change the table of links and waits: how long a revocation takes.
#[corlith_db::test]
async fn cb2_a_table_being_changed_holds_a_revocation_for_seconds_only(db: Db) {
    if db.backend() == corlith_db::Backend::Sqlite {
        return;
    }
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    site.link(&mut ada, draft.id, 7).await;
    let mut reads = site.db.begin().await.expect("begins");
    let one = Query::select().column("id").from(LINKS).to_owned();
    let _: Vec<(Uuid,)> = reads.fetch_all(&one).await.expect("reads");
    let altering = {
        let db = site.db.clone();
        tokio::spawn(async move {
            corlith_db::testing::execute_raw(
                &db,
                "ALTER TABLE content_preview_links ADD COLUMN extra INT",
            )
            .await
        })
    };
    tokio::time::sleep(Duration::from_millis(700)).await;
    let begun = std::time::Instant::now();
    governance::set_user_status(&site.ctx, &operator(), site.ada.id, UserStatus::Blocked)
        .await
        .expect("blocked");
    assert!(begun.elapsed() < Duration::from_secs(10));
    drop(reads);
    altering.await.expect("ends").expect("altered");
    a_minute_later(&site).await;
    assert_eq!(site.stored().await, 0);
}

/// Who signs in again in the same browser goes on in a session of another key, like one who signs out
/// in between: a link made before is not of the new session and does not end with it. It is on the
/// security page and is withdrawn there, and signing out everywhere ends it. The guide says so.
#[corlith_db::test]
async fn cb6_a_link_from_before_signing_in_again_is_ended_by_itself(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    let mut twice = login(&site.app, "ada").await;
    let link = site.link(&mut twice, draft.id, 7).await;
    let body = json!({ "identifier": "ada", "password": PASSWORD });
    let again = post(&mut twice, "/login", body).await;
    assert!(again.status.is_redirection(), "{}", again.text());
    let later = site.link(&mut twice, draft.id, 7).await;
    let mut ada = login(&site.app, "ada").await;
    let page = ada.inertia_get("/account/security").await.page();
    let others = page.props["sessions"]["others"].as_array().expect("others");
    assert_eq!(others.len(), 1, "{others:?}");
    let key = others[0]["key"].as_str().expect("key");
    governance::accounts::end_sessions(ctx, &operator(), site.ada.id, Some(key))
        .await
        .expect("ended");
    assert!(!site.shows(&later).await, "made in the session that ended");
    assert!(site.shows(&link).await);
    governance::accounts::end_sessions(ctx, &operator(), site.ada.id, None)
        .await
        .expect("ended");
    assert_eq!(site.stored().await, 0);
}

/// A token with more than a thousand tokens below it, a link made with the last.
#[corlith_db::test]
async fn cb2_many_tokens_revoked_together_end_their_links(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    token_link(&site, draft.id, None).await;
    let row = Query::select()
        .columns(["id", "created_at"])
        .from(api_tokens::TOKENS_TABLE)
        .to_owned();
    let (made, _): (Uuid, corlith_db::Timestamp) = site.db.fetch_one(&row).await.expect("token");
    let epoch = site
        .ctx
        .users
        .credential_epoch(site.ada.id)
        .await
        .expect("epoch");
    let now = corlith_db::Timestamp::now();
    let later = corlith_db::Timestamp::saturating(chrono::Utc::now() + chrono::TimeDelta::days(9));
    let top = Uuid::now_v7();
    for n in 0..1300_u32 {
        let id = if n == 0 { top } else { Uuid::now_v7() };
        let insert = Query::insert()
            .into_table(api_tokens::TOKENS_TABLE)
            .columns([
                "id",
                "prefix",
                "digest",
                "user_id",
                "name",
                "credential_epoch",
                "created_at",
                "expires_at",
                "parent_id",
            ])
            .values([
                id.into(),
                format!("p{n:07}").into(),
                format!("{n:064}").into(),
                site.ada.id.into(),
                format!("n{n}").into(),
                epoch.into(),
                now.into(),
                later.into(),
                (n > 0).then_some(top).into(),
            ])
            .expect("row")
            .to_owned();
        site.db.execute(&insert).await.expect("stored");
    }
    let below = Query::update()
        .table(api_tokens::TOKENS_TABLE)
        .value("parent_id", top)
        .and_where(Expr::col("id").eq(made))
        .to_owned();
    site.db.execute(&below).await.expect("below");
    api_tokens::revoke(&site.ctx, &operator(), top)
        .await
        .expect("revoked");
    assert_eq!(site.stored().await, 0, "at once, not left for the job");
}

/// A permission taken from a role whose holders have two thousand living links.
#[corlith_db::test]
async fn cb2_many_links_are_looked_at_in_time_or_left(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let now = corlith_db::Timestamp::now();
    let later = corlith_db::Timestamp::saturating(chrono::Utc::now() + chrono::TimeDelta::days(9));
    let epoch = site
        .ctx
        .users
        .credential_epoch(site.ada.id)
        .await
        .expect("epoch");
    for part in 0..20_u32 {
        let mut insert = Query::insert();
        insert.into_table(LINKS).columns([
            "id",
            "digest",
            "item",
            "made_by",
            "maker_epoch",
            "made_at",
            "until",
        ]);
        for n in 0..100_u32 {
            insert
                .values([
                    Uuid::now_v7().into(),
                    format!("{:064}", part * 100 + n).into(),
                    draft.id.into(),
                    site.ada.id.into(),
                    epoch.into(),
                    now.into(),
                    later.into(),
                ])
                .expect("row");
        }
        site.db.execute(&insert).await.expect("stored");
    }
    grant_sharer(&site, false).await;
    a_minute_later(&site).await;
    assert_eq!(site.stored().await, 0);
}

/// The answers about translations name no hidden item, as the item's own do not (CB3).
#[corlith_db::test]
async fn cb3_a_translation_names_no_hidden_item(db: Db) {
    use corlith_kernel::language::{self, Direction, Language, translation};
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let mut settings = ctx.languages.settings().await.expect("settings");
    settings.languages.push(Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    language::save_settings(ctx, &operator(), settings)
        .await
        .expect("languages");
    let author = FieldDefinition::new(name("author"), "Author", name("entity_reference"))
        .settings(json!({ "target_type": "content", "target_subtypes": ["story"], "on_delete": "set_null" }))
        .per_language(true);
    let tale = Subtype::new(name("content"), name("tale"), "Tale").with_field(author);
    ctx.entity_access
        .create_subtype(&operator(), tale)
        .await
        .expect("subtype");
    role(ctx, "anyone", &["content.view_published"]).await;
    user(ctx, "eve", &["anyone"]).await;
    let zora = site.item("Zora", false, json!({})).await;
    let root = ctx
        .access
        .principal_for(Some(site.root.id))
        .await
        .expect("root");
    let edit = |title: &str| EntityEdit {
        title: title.to_owned(),
        published: true,
        fields: serde_json::Map::from_iter([("author".to_owned(), json!(zora.id))]),
    };
    let item = ctx
        .entity_access
        .create(&root, name("content"), name("tale"), edit("Beta"))
        .await
        .expect("item");
    translation::add(ctx, &root, item.id, "fr", None, edit("Bêta"))
        .await
        .expect("translated");
    let mut eve = login(&site.app, "eve").await;
    let hidden = zora.id.to_string();
    let base = format!("/api/v1/types/tale/items/{}", item.id);
    let mut told = Vec::new();
    for path in [
        base.clone(),
        format!("{base}?language=fr"),
        format!("{base}/translations"),
        format!("{base}/translations/fr"),
    ] {
        let answer = eve.get(&path).await;
        assert_eq!(answer.status, StatusCode::OK, "{path}");
        if answer.text().contains(&hidden) {
            told.push(path);
        }
    }
    assert!(told.is_empty(), "the hidden item's id is in {told:?}");
}

/// With sessions kept in memory there is no table that says whether one was ended, and nothing asks
/// it: a link is made in such a session, shows, is listed, and ends with its maker's right.
#[corlith_db::test]
async fn cb1_a_link_is_made_in_a_session_kept_in_memory(db: Db) {
    let app = app_with(db.clone(), corlith_kernel::AppBuilder::memory_sessions).await;
    let site = Site::of(app, db, ManualClock::new(chrono::Utc::now())).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    let link = site.link(&mut ada, draft.id, 7).await;
    assert!(site.shows(&link).await);
    let made_in = Query::select().column("made_in").from(LINKS).to_owned();
    let (made_in,): (Option<String>,) = site.db.fetch_one(&made_in).await.expect("reads");
    assert_eq!(made_in, None);
    let page = ada.inertia_get("/account/security").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.text());
    share::prune(ctx).await.expect("prunes");
    assert!(site.shows(&link).await);
    grant_sharer(&site, false).await;
    assert_eq!(site.stored().await, 0);
}

/// A change that names an account, token or agent ends its links whatever their time (CB5).
#[corlith_db::test]
async fn cb5_links_whose_time_is_over_go_with_their_maker(db: Db) {
    use corlith_kernel::governance::agents;
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    let (agent, _) = agent_link(&site, draft.id, "helper").await;
    let mut ada = login(&site.app, "ada").await;
    site.link(&mut ada, draft.id, 1).await;
    site.clock.advance(Duration::from_secs(60 * 60 * 24 * 40));
    assert_eq!(site.stored().await, 2);
    agents::pause(ctx, &operator(), agent)
        .await
        .expect("paused");
    assert_eq!(site.stored().await, 1);
    governance::set_user_status(ctx, &operator(), site.ada.id, UserStatus::Blocked)
        .await
        .expect("blocked");
    assert_eq!(site.stored().await, 0);
}
