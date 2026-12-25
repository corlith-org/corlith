//! Notices of new approval requests: who gets one, what it gives away, and that nobody can fill a
//! mailbox by filing requests.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request};
use chrono::Utc;
use corlith_auth::{NewRole, NewUser, RoleLoan, User, UserStatus};
use corlith_cache::ManualClock;
use corlith_core::{Identifier, Settings};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query};
use corlith_db::sqlx::types::Json;
use corlith_entity::{Entity, FieldDefinition, Subtype};
use corlith_http::testing::TestClient;
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::agents::{self, Budgets, NewAgent, NewAgentToken};
use corlith_kernel::governance::approval_notices::{choose, tell, wanted};
use corlith_kernel::governance::approvals::{self, APPROVALS_DECIDE};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::tools::{Invoker, OperatorKey};
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use corlith_mail::Email;
use corlith_mail::testing::MemoryTransport;
use serde_json::json;
use uuid::Uuid;

const DELETES: [&str; 5] = [
    "admin.access",
    "content.view_published",
    "content.view_unpublished",
    "content.note.edit_any",
    "content.note.delete_any",
];

struct Site {
    app: App,
    clock: Arc<ManualClock>,
    mail: MemoryTransport,
    token: String,
}

async fn role(ctx: &AppContext, name: &str, permissions: &[&str]) {
    let authorized = corlith_auth::testing::authorized();
    let role = NewRole {
        name: name.to_owned(),
        label: name.to_owned(),
        position: 0,
        is_admin: false,
    };
    ctx.roles.create(&authorized, role).await.expect("role");
    ctx.roles
        .set_permissions(&authorized, name, permissions.iter().copied())
        .await
        .expect("grants");
}

async fn user(ctx: &AppContext, name: &str, roles: &[&str]) -> User {
    let authorized = corlith_auth::testing::authorized();
    let new = NewUser::new(
        name,
        format!("{name}@example.com"),
        "correct horse battery staple",
    );
    let user = ctx.users.create(&authorized, new).await.expect("user");
    ctx.users
        .assign_roles(&authorized, user.id, roles.iter().copied())
        .await
        .expect("roles");
    user
}

impl Site {
    /// `ada` may decide and delete; `dan` may decide, and delete nothing; `eve` may delete, and
    /// decide nothing; `bob` is blocked. A token of ada's agent may ask.
    async fn new(db: Db, change: impl FnOnce(&mut Settings)) -> Self {
        let clock = ManualClock::new(Utc::now());
        let mail = MemoryTransport::new();
        let app = AppBuilder::testing(db)
            .clock(clock.clone())
            .mail_transport(Arc::new(mail.clone()))
            .settings(|settings| {
                settings.api.enabled = true;
                change(settings);
            })
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        let operator = Actor::testing_operator();
        let name = |value: &str| Identifier::new(value).expect("identifier");
        let note = Subtype::new(name("content"), name("note"), "Note")
            .with_field(FieldDefinition::new(name("body"), "Body", name("text")));
        ctx.entity_access
            .create_subtype(&operator, note)
            .await
            .expect("subtype");
        role(ctx, "keeper", &[&DELETES[..], &[APPROVALS_DECIDE]].concat()).await;
        role(ctx, "decider", &["admin.access", APPROVALS_DECIDE]).await;
        role(ctx, "writer", &DELETES).await;
        let ada = user(ctx, "ada", &["keeper"]).await;
        user(ctx, "dan", &["decider"]).await;
        user(ctx, "eve", &["writer"]).await;
        let bob = user(ctx, "bob", &["keeper"]).await;
        governance::set_user_status(ctx, &operator, bob.id, UserStatus::Blocked)
            .await
            .expect("blocked");
        approvals::enable(ctx, &operator).await.expect("on");
        let agent = NewAgent {
            name: "helper".to_owned(),
            owner: ada.id,
            budgets: Budgets::default(),
        };
        let agent = agents::create(ctx, &operator, agent).await.expect("agent");
        let token = NewAgentToken {
            name: "worker".to_owned(),
            scopes: DELETES.iter().map(|scope| (*scope).to_owned()).collect(),
            expires_in_days: None,
        };
        let token = agents::create_token(ctx, &operator, agent.id, token)
            .await
            .expect("token");
        let token = token.token.expose().to_owned();
        Self {
            app,
            clock,
            mail,
            token,
        }
    }

    fn ctx(&self) -> &AppContext {
        self.app.context()
    }

    /// The agent asks to delete a new note called `title`: the request's id.
    async fn asked(&self, title: &str) -> String {
        let root = Invoker::operator(&OperatorKey::testing());
        let edit = EntityEdit {
            title: title.to_owned(),
            published: false,
            fields: serde_json::Map::new(),
        };
        let name = |value: &str| Identifier::new(value).expect("identifier");
        let note: Entity = self
            .ctx()
            .entity_access
            .create(root.principal(), name("content"), name("note"), edit)
            .await
            .expect("created");
        let input = json!({
            "tool": "content.delete",
            "input": { "type": "note", "id": note.id },
            "reason": "out of date",
        });
        let request = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/tools/approval.ask")
            .header("authorization", format!("Bearer {}", self.token))
            .header("content-type", "application/json")
            .body(Body::from(input.to_string()))
            .expect("request");
        let answer = TestClient::new(self.app.router())
            .send_without_xsrf(request)
            .await;
        assert_eq!(answer.status.as_u16(), 200, "{}", answer.text());
        note.id.to_string()
    }

    async fn later(&self, minutes: u64) {
        self.clock.advance(Duration::from_secs(minutes * 60));
    }

    /// What is sent when the site looks for people to tell.
    async fn told(&self) -> Vec<Email> {
        tell(self.ctx()).await.expect("told");
        InlineRunner::new(self.ctx().jobs.jobs().clone())
            .run_due()
            .await
            .expect("runs");
        self.mail.take()
    }
}

fn to(mails: &[Email]) -> Vec<String> {
    let mut to: Vec<String> = mails
        .iter()
        .flat_map(|mail| mail.to.iter().map(|to| to.address().to_string()))
        .collect();
    to.sort();
    to
}

#[corlith_db::test]
async fn whoever_could_approve_a_request_is_told_and_nobody_else(db: Db) {
    let site = Site::new(db, |_| {}).await;
    let note = site.asked("Secret plans").await;
    // The database's clock, which stamps a request, runs a little ahead of the test's.
    site.clock.set(Utc::now() + chrono::TimeDelta::seconds(30));
    assert!(site.told().await.is_empty(), "it may still be written");
    site.later(2).await;
    let mails = site.told().await;
    assert_eq!(to(&mails), ["ada@example.com"]);
    let text = mails[0].text.clone().expect("text");
    let html = mails[0].html.clone().expect("html");
    let inbox = format!("{}/admin/approvals", site.ctx().settings.app.base_url);
    assert!(text.contains(&format!("{inbox}/")), "{text}");
    for hidden in [
        "Secret plans",
        "content.delete",
        "helper",
        "worker",
        "out of date",
        note.as_str(),
        "approve?",
    ] {
        let subject = &mails[0].subject;
        assert!(!text.contains(hidden), "{hidden}: {text}");
        assert!(!html.contains(hidden), "{hidden}: {html}");
        assert!(!subject.contains(hidden), "{hidden}: {subject}");
    }
    // Each is told of once.
    site.later(24 * 60).await;
    assert!(site.told().await.is_empty());
}

#[corlith_db::test]
async fn many_requests_are_one_message(db: Db) {
    let site = Site::new(db, |_| {}).await;
    site.asked("First").await;
    site.later(2).await;
    assert_eq!(site.told().await.len(), 1);
    for number in 0..12 {
        site.asked(&format!("Note {number}")).await;
    }
    site.later(5).await;
    assert!(site.told().await.is_empty(), "within the hour");
    site.later(60).await;
    let mails = site.told().await;
    assert_eq!(mails.len(), 1);
    let text = mails[0].text.clone().expect("text");
    assert!(text.contains("12"), "{text}");
    assert_eq!(text.matches("/admin/approvals/").count(), 10, "{text}");
}

#[corlith_db::test]
async fn a_message_queued_twice_is_sent_once(db: Db) {
    let site = Site::new(db, |_| {}).await;
    site.asked("First").await;
    site.later(2).await;
    assert_eq!(site.told().await.len(), 1);
    // The server stopped before it wrote down that ada was told.
    let store = site
        .ctx()
        .kv
        .namespace(Identifier::new("approval_notices").expect("a name"));
    for key in store.keys("told:").await.expect("read") {
        store.delete(&key).await.expect("deleted");
    }
    assert!(site.told().await.is_empty());
}

#[corlith_db::test]
async fn the_site_can_turn_them_off(db: Db) {
    let site = Site::new(db, |settings| settings.approvals.notices = false).await;
    site.asked("First").await;
    site.later(2).await;
    assert!(site.told().await.is_empty());
}

/// The accounts something is kept of, by what was looked at for them.
async fn kept(ctx: &AppContext) -> String {
    let store = ctx
        .kv
        .namespace(Identifier::new("approval_notices").expect("a name"));
    store.keys("told:").await.expect("read").join(" ")
}

async fn account(ctx: &AppContext, name: &str) -> User {
    let found = ctx.users.find_by_username(name).await.expect("read");
    found.expect("there")
}

/// A request that a person could not decide is theirs once they may make the call, and they are
/// told of it then, once (seventy-ninth review BT8).
#[corlith_db::test]
async fn whoever_is_given_the_right_later_is_told_of_what_still_waits(db: Db) {
    let site = Site::new(db, |_| {}).await;
    let ctx = site.ctx();
    site.asked("First").await;
    site.later(2).await;
    assert_eq!(to(&site.told().await), ["ada@example.com"]);
    site.later(61).await;
    assert!(site.told().await.is_empty(), "dan may delete nothing");

    let decider = [&DELETES[..], &[APPROVALS_DECIDE]].concat();
    ctx.roles
        .set_permissions(&corlith_auth::testing::authorized(), "decider", decider)
        .await
        .expect("grants");
    site.later(61).await;
    assert_eq!(to(&site.told().await), ["dan@example.com"]);
    site.later(61).await;
    assert!(site.told().await.is_empty(), "once");
}

/// Ids are made from the clock of the server that takes a request: one from a server whose clock
/// is behind sorts before others already told of, and is told of all the same.
#[corlith_db::test]
async fn a_request_with_an_older_id_is_told_of(db: Db) {
    // The site's own handle does not write the requests.
    let raw = db.clone();
    let site = Site::new(db, |_| {}).await;
    site.asked("First").await;
    site.later(2).await;
    assert_eq!(site.told().await.len(), 1);
    site.asked("Second").await;
    let all = Query::select()
        .column("id")
        .from(approvals::REQUESTS_TABLE)
        .order_by("id", Order::Asc)
        .to_owned();
    let ids: Vec<(Uuid,)> = raw.fetch_all(&all).await.expect("read");
    let (first, second) = (ids[0].0, ids[1].0);
    // An id begins with its time in milliseconds, 48 bits: this one is of an hour earlier.
    let mut bytes = *second.as_bytes();
    let mut time = [0; 8];
    time[2..].copy_from_slice(&bytes[..6]);
    let time = u64::from_be_bytes(time) - 3_600_000;
    bytes[..6].copy_from_slice(&time.to_be_bytes()[2..]);
    let older = Uuid::from_bytes(bytes);
    assert!(older < first);
    let moved = Query::update()
        .table(approvals::REQUESTS_TABLE)
        .value("id", older)
        .and_where(Expr::col("id").eq(second))
        .to_owned();
    raw.execute(&moved).await.expect("moved");
    site.later(61).await;
    let mails = site.told().await;
    assert_eq!(mails.len(), 1);
    let text = mails[0].text.clone().expect("text");
    assert!(text.contains(&older.to_string()), "{text}");
}

/// Whoever decides by a lent role is told while they have it. Once it is over they are told
/// nothing more, and what was kept of them goes.
#[corlith_db::test]
async fn a_lent_role_is_told_until_it_ends_and_nothing_is_kept_after(db: Db) {
    let site = Site::new(db, |_| {}).await;
    let ctx = site.ctx();
    let eve = account(ctx, "eve").await;
    let loan = RoleLoan {
        user_id: eve.id,
        role: "keeper".to_owned(),
        ends_at: Utc::now() + chrono::TimeDelta::hours(1),
        given_by: "plugin:test".to_owned(),
    };
    let authorized = corlith_auth::testing::authorized();
    ctx.users.lend_role(&authorized, &loan).await.expect("lent");
    site.asked("First").await;
    site.later(2).await;
    let both = ["ada@example.com", "eve@example.com"];
    assert_eq!(to(&site.told().await), both);
    assert!(kept(ctx).await.contains(&eve.id.to_string()));

    ctx.users
        .end_loans(&authorized, &[loan])
        .await
        .expect("over");
    site.asked("Second").await;
    site.later(61).await;
    assert_eq!(to(&site.told().await), ["ada@example.com"]);
    assert!(!kept(ctx).await.contains(&eve.id.to_string()));
}

/// What was kept of an account that decides no longer goes also when no notices are sent.
#[corlith_db::test]
async fn nothing_is_kept_of_who_decides_no_longer_with_notices_off(db: Db) {
    let site = Site::new(db.clone(), |_| {}).await;
    let ctx = site.ctx();
    site.asked("First").await;
    site.later(2).await;
    assert_eq!(site.told().await.len(), 1);
    let ada = account(ctx, "ada").await.id.to_string();
    let off = AppBuilder::testing(db)
        .settings(|settings| settings.approvals.notices = false)
        .build()
        .await
        .expect("builds");
    tell(off.context()).await.expect("nothing sent");
    assert!(kept(ctx).await.contains(&ada), "she decides");
    let operator = Actor::testing_operator();
    let id = account(ctx, "ada").await.id;
    governance::set_user_status(ctx, &operator, id, UserStatus::Blocked)
        .await
        .expect("blocked");
    tell(off.context()).await.expect("nothing sent");
    assert!(!kept(ctx).await.contains(&ada));
}

/// A preview has the accounts and the requests of the site it is a copy of, and tells nobody.
#[corlith_db::test]
async fn a_preview_tells_nobody(db: Db) {
    let site = Site::new(db.clone(), |_| {}).await;
    site.asked("First").await;
    site.later(2).await;
    let clock = site.clock.clone();
    let preview = AppBuilder::testing(db)
        .clock(clock)
        .mail_transport(Arc::new(site.mail.clone()))
        .settings(|settings| settings.preview.name = Some("trial".to_owned()))
        .build()
        .await
        .expect("builds");
    assert_eq!(tell(preview.context()).await.expect("nothing sent"), 0);
    assert_eq!(kept(site.ctx()).await, "", "nobody was looked at");
    assert_eq!(site.told().await.len(), 1, "the site itself does");
}

/// An account turns the notices off for itself: others are told as before, and what waited is
/// told when it turns them on again.
#[corlith_db::test]
async fn an_account_turns_them_off_for_itself(db: Db) {
    let site = Site::new(db, |_| {}).await;
    let ctx = site.ctx();
    let ada = account(ctx, "ada").await;
    assert!(wanted(ctx, ada.id).await.expect("read"), "on by default");
    choose(ctx, ada.id, false).await.expect("chosen");
    assert!(!wanted(ctx, ada.id).await.expect("read"));
    let dan = account(ctx, "dan").await;
    let decider = [&DELETES[..], &[APPROVALS_DECIDE]].concat();
    ctx.roles
        .set_permissions(&corlith_auth::testing::authorized(), "decider", decider)
        .await
        .expect("grants");
    site.asked("First").await;
    site.later(2).await;
    assert_eq!(to(&site.told().await), ["dan@example.com"]);
    assert!(wanted(ctx, dan.id).await.expect("read"));

    choose(ctx, ada.id, true).await.expect("chosen");
    site.later(61).await;
    assert_eq!(to(&site.told().await), ["ada@example.com"]);
}

/// The mail to somebody who may decide is a sensitive job, as every mail the site sends to an
/// account: the address is gone from it once it is sent.
#[corlith_db::test]
async fn the_notice_leaves_no_address_in_the_queue(db: Db) {
    let site = Site::new(db, |_| {}).await;
    site.asked("First").await;
    site.later(2).await;
    tell(site.ctx()).await.expect("told");
    let stored = async || -> Vec<(bool, Option<Json<serde_json::Value>>)> {
        site.ctx()
            .db
            .fetch_all(
                &Query::select()
                    .columns(["sensitive", "payload"])
                    .from("jobs")
                    .and_where(Expr::col("sensitive").eq(true))
                    .to_owned(),
            )
            .await
            .expect("read")
    };
    let holds = |rows: &[(bool, Option<Json<serde_json::Value>>)]| {
        rows.iter()
            .filter_map(|(_, payload)| payload.as_ref())
            .any(|json| json.0.to_string().contains("ada@example.com"))
    };
    assert!(
        holds(&stored().await),
        "a sensitive job carries the address"
    );
    InlineRunner::new(site.ctx().jobs.jobs().clone())
        .run_due()
        .await
        .expect("runs");
    assert_eq!(to(&site.mail.take()), ["ada@example.com"]);
    assert!(!holds(&stored().await), "and no longer once it is sent");
}
