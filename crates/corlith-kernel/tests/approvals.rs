//! The approval inbox (ARCHITECTURE "The approval inbox and undo"), on every backend, as whoever
//! would abuse it meets it: off until a person turns it on; a token's word approves nothing; what
//! runs is what was shown, once, and never more than the asker and the approver may both do; a
//! request dies with its asker, and cannot be piled up or dressed up as the site's own words.

use axum::body::Body;
use axum::http::{Method, Request};
use corlith_auth::{NewRole, NewUser, User, UserStatus};
use corlith_core::{Error, HookBus, Identifier, Result, handler_fn};
use corlith_db::Db;
use corlith_db::Timestamp;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::{DeletionHold, Entity, FieldDefinition, HeldVersions, Subtype};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::governance::agents::{self, Agent, Budgets, NewAgent, NewAgentToken};
use corlith_kernel::governance::approvals::{
    self, APPROVALS_DECIDE, MAX_PER_ASKER, MAX_WAITING, State, Swept,
};
use corlith_kernel::governance::{self, Actor, AuditQuery, Bearer, Origin, Source};
use corlith_kernel::language::{self, Direction, Language, LanguageSettings};
use corlith_kernel::terms;
use corlith_kernel::tools::{Front, Invoker, OperatorKey};
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";
const NOTES: [&str; 5] = [
    "admin.access",
    "content.view_published",
    "content.view_unpublished",
    "content.note.edit_any",
    "content.note.delete_any",
];

struct Site {
    app: App,
    /// The agent's owner, who may delete notes and decide.
    ada: User,
    helper: Agent,
    token: String,
}

async fn role(ctx: &AppContext, role: &str, permissions: &[&str]) {
    let authorized = corlith_auth::testing::authorized();
    ctx.roles
        .create(
            &authorized,
            NewRole {
                name: role.to_owned(),
                label: role.to_owned(),
                position: 0,
                is_admin: false,
            },
        )
        .await
        .expect("role");
    grants(ctx, role, permissions).await;
}

async fn grants(ctx: &AppContext, role: &str, permissions: &[&str]) {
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
    let authorized = corlith_auth::testing::authorized();
    let user = ctx
        .users
        .create(
            &authorized,
            NewUser::new(username, format!("{username}@example.com"), PASSWORD),
        )
        .await
        .expect("user");
    ctx.users
        .assign_roles(&authorized, user.id, roles.iter().copied())
        .await
        .expect("roles");
    user
}

/// `username`'s signed-in session, stepped up or not.
async fn session(ctx: &AppContext, user: &User, stepped_up: bool) -> Invoker {
    let principal = ctx
        .access
        .principal_for(Some(user.id))
        .await
        .expect("principal");
    let actor = Actor::for_request(
        &principal,
        Origin::testing(Bearer::Session, stepped_up).with_session("0123456789abcdef".to_owned()),
        Source::Admin,
    );
    Invoker::of(principal, actor, Front::Api)
}

fn operator() -> Invoker {
    Invoker::operator(&OperatorKey::testing())
}

impl Site {
    /// A site with the `note` type, `ada` (role `keeper`) and her agent with a token, which takes
    /// requests.
    async fn new(db: Db) -> Self {
        let site = Self::off(db).await;
        approvals::enable(site.ctx(), &Actor::testing_operator())
            .await
            .expect("turned on");
        site
    }

    async fn off(db: Db) -> Self {
        let app = AppBuilder::testing(db)
            .settings(|settings| settings.api.enabled = true)
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        let name = |value: &str| Identifier::new(value).expect("identifier");
        ctx.entity_access
            .create_subtype(
                &Actor::testing_operator(),
                Subtype::new(name("content"), name("note"), "Note")
                    .with_field(FieldDefinition::new(name("body"), "Body", name("text"))),
            )
            .await
            .expect("subtype");
        role(ctx, "keeper", &[&NOTES[..], &[APPROVALS_DECIDE]].concat()).await;
        let ada = user(ctx, "ada", &["keeper"]).await;
        let helper = agents::create(
            ctx,
            &Actor::testing_operator(),
            NewAgent {
                name: "helper".to_owned(),
                owner: ada.id,
                budgets: Budgets::default(),
            },
        )
        .await
        .expect("agent");
        let token = token(ctx, &helper, &[&NOTES[..], &[APPROVALS_DECIDE]].concat()).await;
        Self {
            app,
            ada,
            helper,
            token,
        }
    }

    fn ctx(&self) -> &AppContext {
        self.app.context()
    }

    async fn note(&self, title: &str) -> Entity {
        let root = operator();
        self.ctx()
            .entity_access
            .create(
                root.principal(),
                Identifier::new("content").expect("type"),
                Identifier::new("note").expect("subtype"),
                edit(title),
            )
            .await
            .expect("created")
    }

    async fn there(&self, id: Uuid) -> bool {
        self.ctx().entities.get_raw(id).await.is_ok()
    }

    async fn call(&self, tool: &str, input: &Value) -> TestResponse {
        self.call_with(&self.token, tool, input).await
    }

    async fn call_with(&self, token: &str, tool: &str, input: &Value) -> TestResponse {
        let request = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/v1/tools/{tool}?confirm=true"))
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(Body::from(input.to_string()))
            .expect("request");
        TestClient::new(self.app.router())
            .send_without_xsrf(request)
            .await
    }

    /// The agent asks to delete `note`: the request's id.
    async fn asks(&self, note: &Entity) -> Uuid {
        let asked = self.call("approval.ask", &deletion(note)).await;
        assert_eq!(asked.status.as_u16(), 200, "{}", asked.text());
        let asked = asked.json();
        let id = find(&asked, "request").as_str().expect("an id").to_owned();
        Uuid::try_parse(&id).expect("a uuid")
    }

    async fn plan(&self, id: Uuid) -> String {
        approvals::show(self.ctx(), &operator(), id)
            .await
            .expect("shown")
            .request
            .plan_digest
    }

    async fn state(&self, id: Uuid) -> State {
        approvals::show(self.ctx(), &operator(), id)
            .await
            .expect("shown")
            .request
            .state
    }

    async fn approve(&self, by: &Invoker, id: Uuid) -> Result<approvals::Decided> {
        approvals::approve(self.ctx(), by, id, &self.plan(id).await).await
    }

    async fn records(&self, action: &str) -> Vec<governance::AuditEntry> {
        corlith_kernel::revisions::carry_out(self.ctx())
            .await
            .expect("the records of content");
        let query = AuditQuery {
            action: Some(action.to_owned()),
            limit: 50,
            ..AuditQuery::default()
        };
        governance::audit_log(self.ctx(), &query)
            .await
            .expect("log")
            .entries
    }
}

fn edit(title: &str) -> EntityEdit {
    EntityEdit {
        title: title.to_owned(),
        published: false,
        fields: serde_json::Map::new(),
    }
}

fn deletion(note: &Entity) -> Value {
    json!({
        "tool": "content.delete",
        "input": { "type": "note", "id": note.id },
        "reason": "it is out of date",
    })
}

/// The member `name` wherever the envelope keeps it.
fn find<'a>(value: &'a Value, name: &str) -> &'a Value {
    fn search<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
        match value {
            Value::Object(map) => map
                .get(name)
                .or_else(|| map.values().find_map(|inner| search(inner, name))),
            Value::Array(list) => list.iter().find_map(|inner| search(inner, name)),
            _ => None,
        }
    }
    search(value, name).unwrap_or(&Value::Null)
}

async fn token(ctx: &AppContext, agent: &Agent, scopes: &[&str]) -> String {
    agents::create_token(
        ctx,
        &Actor::testing_operator(),
        agent.id,
        NewAgentToken {
            name: "worker".to_owned(),
            scopes: scopes.iter().map(|scope| (*scope).to_owned()).collect(),
            expires_in_days: None,
        },
    )
    .await
    .expect("token")
    .token
    .expose()
    .to_owned()
}

fn denied<T>(result: &Result<T>) -> bool {
    matches!(result, Err(Error::AccessDenied(_)))
}

fn conflict<T>(result: &Result<T>) -> bool {
    matches!(result, Err(Error::Conflict(_)))
}

/// Off on a new site: a token is refused as before the inbox, and turning it on takes a stepped-up
/// full administrator, never a token.
#[corlith_db::test]
async fn nothing_can_be_asked_until_an_administrator_says_so(db: Db) {
    let site = Site::off(db).await;
    let ctx = site.ctx();
    let note = site.note("Old").await;
    let refused = site.call("approval.ask", &deletion(&note)).await;
    assert_eq!(refused.status.as_u16(), 403, "{}", refused.text());
    let refused = site.call("approval.enable", &json!({})).await;
    assert_eq!(refused.status.as_u16(), 403, "{}", refused.text());

    let ada = session(ctx, &site.ada, true).await;
    let not_enough = approvals::enable(ctx, ada.actor()).await;
    assert!(denied(&not_enough), "{not_enough:?}");
    let root = user(ctx, "root", &["administrator"]).await;
    let plain = session(ctx, &root, false).await;
    assert!(
        approvals::enable(ctx, plain.actor()).await.is_err(),
        "without a step-up"
    );
    assert!(!approvals::enabled(ctx).await.expect("read"));
    let root = session(ctx, &root, true).await;
    approvals::enable(ctx, root.actor())
        .await
        .expect("turned on");
    let id = site.asks(&note).await;
    // Turned off, what waited ends.
    let ended = approvals::disable(ctx, ada.actor()).await.expect("off");
    assert_eq!(ended, 1);
    assert_eq!(site.state(id).await, State::Ended);
    assert!(site.there(note.id).await);
}

/// The way it is meant: the agent asks, its owner approves, it runs once as the owner, and both are
/// named; the agent learns how it ended.
#[corlith_db::test]
async fn an_owner_approves_their_agents_request_and_it_runs_once(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let note = site.note("Old").await;
    // The tool itself stays refused, confirmed or not.
    let direct = site
        .call("content.delete", &json!({ "type": "note", "id": note.id }))
        .await;
    assert_eq!(direct.status.as_u16(), 403, "{}", direct.text());
    let id = site.asks(&note).await;
    assert_eq!(site.asks(&note).await, id, "the same call waits once");
    assert!(site.there(note.id).await, "asking runs nothing");

    let ada = session(ctx, &site.ada, false).await;
    let shown = approvals::show(ctx, &ada, id).await.expect("shown");
    assert!(shown.readable);
    assert_eq!(shown.agent.as_deref(), Some("helper"));
    assert!(shown.request.plan.text.join("\n").contains("Old"));
    let ran = site.approve(&ada, id).await.expect("approved");
    assert_eq!(ran.tool, "content.delete");
    assert!(!site.there(note.id).await);
    let again = site.approve(&ada, id).await;
    assert!(conflict(&again), "{again:?}");

    let mine = site.call("approval.mine", &json!({})).await.json();
    assert_eq!(find(&mine, "state"), "done", "{mine}");
    let approved = site.records("approval.approve").await;
    assert_eq!(approved.len(), 1);
    assert_eq!(approved[0].actor_id, Some(site.ada.id.to_string()));
    assert_eq!(
        approved[0].summary["asker"]["agent"],
        json!(site.helper.id),
        "{:?}",
        approved[0].summary
    );
    let deleted = site.records("content.delete").await;
    assert_eq!(
        deleted[0].actor_id,
        Some(site.ada.id.to_string()),
        "the approver's own"
    );
    assert_eq!(site.records("approval.outcome").await.len(), 1);
}

/// Exploit: the agent approves its own request, and so does its owner's token, whatever its scope.
#[corlith_db::test]
async fn no_token_decides_anything(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let note = site.note("Old").await;
    let id = site.asks(&note).await;
    let plan = site.plan(id).await;
    for (tool, input) in [
        ("approval.approve", json!({ "request": id, "plan": plan })),
        ("approval.refuse", json!({ "request": id })),
        ("approval.disable", json!({})),
    ] {
        let refused = site.call(tool, &input).await;
        assert_eq!(refused.status.as_u16(), 403, "{tool}: {}", refused.text());
    }
    // Past the executor: the module itself refuses a token's actor, stepped up or not.
    let principal = ctx
        .access
        .principal_for(Some(site.ada.id))
        .await
        .expect("principal");
    let origins = [
        Origin::testing(Bearer::Token, true),
        Origin::testing(Bearer::Session, true).testing_agent(site.helper.id),
    ];
    for origin in origins {
        let actor = Actor::for_request(&principal, origin, Source::Api);
        let token = Invoker::of(principal.clone(), actor, Front::Api);
        let refused = approvals::approve(ctx, &token, id, &plan).await;
        assert!(denied(&refused), "{refused:?}");
        assert!(denied(
            &approvals::refuse(ctx, token.actor(), id, None).await
        ));
        assert!(denied(&approvals::disable(ctx, token.actor()).await));
    }
    assert_eq!(site.state(id).await, State::Waiting);
    assert!(site.there(note.id).await);
}

/// Exploit: a request borrows the approver's rights, or lends the asker's. What runs is within what
/// both may do as they stand.
#[corlith_db::test]
async fn an_approval_adds_nobodys_rights_to_anybody(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    // Asked for beyond the asker's own scope: refused at once, whoever would approve.
    let note = site.note("Old").await;
    let narrow = token(ctx, &site.helper, &["admin.access"]).await;
    let refused = site
        .call_with(&narrow, "approval.ask", &deletion(&note))
        .await;
    assert!(refused.status.is_client_error(), "{}", refused.text());

    // Somebody who may decide but not delete neither reads it nor runs it; it goes on waiting.
    let id = site.asks(&note).await;
    role(ctx, "decider", &["admin.access", APPROVALS_DECIDE]).await;
    let dan = user(ctx, "dan", &["decider"]).await;
    let dan = session(ctx, &dan, true).await;
    let shown = approvals::show(ctx, &dan, id).await.expect("told of it");
    assert!(!shown.readable);
    assert_eq!(shown.request.input, Value::Null);
    assert_eq!(shown.request.reason, "");
    assert!(site.approve(&dan, id).await.is_err());
    assert_eq!(site.state(id).await, State::Waiting);
    // Nor somebody who may delete but not decide.
    role(ctx, "eraser", &NOTES).await;
    let eve = user(ctx, "eve", &["eraser"]).await;
    let eve = session(ctx, &eve, true).await;
    assert!(denied(&site.approve(&eve, id).await));

    // The asker loses the right: not even the operator's approval gives it back.
    let less: Vec<&str> = NOTES
        .into_iter()
        .filter(|permission| *permission != "content.note.delete_any")
        .chain([APPROVALS_DECIDE])
        .collect();
    grants(ctx, "keeper", &less).await;
    let refused = site.approve(&operator(), id).await;
    assert!(refused.is_err(), "{refused:?}");
    assert!(site.there(note.id).await);
    assert_eq!(site.state(id).await, State::Ended);
}

/// Exploit: the item is changed after the person looked. The approval of the old plan runs
/// nothing, and the new plan is there to look at.
#[corlith_db::test]
async fn an_approval_is_of_the_plan_that_was_shown(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let note = site.note("Old").await;
    let id = site.asks(&note).await;
    let plan = site.plan(id).await;
    let ada = session(ctx, &site.ada, true).await;
    assert!(conflict(
        &approvals::approve(ctx, &ada, id, "another plan").await
    ));
    ctx.entity_access
        .update(
            operator().principal(),
            note.id,
            note.revision_id,
            edit("Precious"),
        )
        .await
        .expect("changed");
    let stale = approvals::approve(ctx, &ada, id, &plan).await;
    assert!(conflict(&stale), "{stale:?}");
    assert!(site.there(note.id).await);
    let shown = approvals::show(ctx, &ada, id).await.expect("shown");
    assert_eq!(shown.request.state, State::Waiting);
    assert_ne!(shown.request.plan_digest, plan);
    assert!(shown.request.plan.text.join("\n").contains("Precious"));
    assert!(
        conflict(&approvals::approve(ctx, &ada, id, &plan).await),
        "the old plan stays refused"
    );
    site.approve(&ada, id).await.expect("the new one runs");
    assert!(!site.there(note.id).await);
}

/// Exploit: two people approve at once. One call runs.
#[corlith_db::test]
async fn two_approvals_at_once_run_one_call(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let note = site.note("Old").await;
    let id = site.asks(&note).await;
    let plan = site.plan(id).await;
    let ada = session(ctx, &site.ada, true).await;
    let root = operator();
    let (one, two) = tokio::join!(
        approvals::approve(ctx, &ada, id, &plan),
        approvals::approve(ctx, &root, id, &plan)
    );
    assert_eq!(
        usize::from(one.is_ok()) + usize::from(two.is_ok()),
        1,
        "{one:?} {two:?}"
    );
    assert_eq!(site.records("approval.approve").await.len(), 1);
    assert_eq!(site.records("content.delete").await.len(), 1);
}

/// A request dies with its asker, in the change that stops it, and does not come back with it.
#[corlith_db::test]
async fn a_request_ends_with_its_asker(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let by = Actor::testing_operator();
    let note = site.note("Old").await;

    let id = site.asks(&note).await;
    agents::pause(ctx, &by, site.helper.id)
        .await
        .expect("paused");
    agents::resume(ctx, &by, site.helper.id)
        .await
        .expect("resumed");
    assert_eq!(
        site.state(id).await,
        State::Ended,
        "resuming revives nothing"
    );

    let id = site.asks(&note).await;
    agents::pause_all(ctx, &by).await.expect("all paused");
    agents::resume_all(ctx, &by).await.expect("resumed");
    assert_eq!(site.state(id).await, State::Ended);

    let id = site.asks(&note).await;
    governance::set_user_status(ctx, &by, site.ada.id, UserStatus::Blocked)
        .await
        .expect("blocked");
    assert_eq!(site.state(id).await, State::Ended);
    let refused = site.approve(&operator(), id).await;
    assert!(conflict(&refused), "{refused:?}");
    governance::set_user_status(ctx, &by, site.ada.id, UserStatus::Active)
        .await
        .expect("active");

    let fresh = token(ctx, &site.helper, &NOTES).await;
    let asked = site
        .call_with(&fresh, "approval.ask", &deletion(&note))
        .await;
    let id = find(&asked.json(), "request")
        .as_str()
        .expect("asked")
        .to_owned();
    agents::delete(ctx, &by, site.helper.id)
        .await
        .expect("deleted");
    let id = Uuid::try_parse(&id).expect("a uuid");
    assert_eq!(site.state(id).await, State::Ended);
    assert!(site.there(note.id).await);
}

/// Exploit: an asker stopped behind the gate's back (its token expired, say) is found out when it
/// is approved.
#[corlith_db::test]
async fn an_asker_that_expired_is_found_out_at_the_approval(db: Db) {
    let site = Site::new(db.clone()).await;
    let note = site.note("Old").await;
    let id = site.asks(&note).await;
    let past =
        Timestamp::from_datetime(chrono::Utc::now() - chrono::TimeDelta::hours(1)).expect("a time");
    db.execute(
        &Query::update()
            .table("api_tokens")
            .value("expires_at", past)
            .and_where(Expr::col("agent_id").eq(site.helper.id))
            .to_owned(),
    )
    .await
    .expect("expired");
    let refused = site.approve(&operator(), id).await;
    assert!(conflict(&refused), "{refused:?}");
    assert!(site.there(note.id).await);
    assert_eq!(site.state(id).await, State::Ended);
}

/// Exploit: a request for what changes authority, or is not destructive, or holds a secret.
#[corlith_db::test]
async fn only_the_listed_tools_can_be_asked_for(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let root = user(ctx, "root", &["administrator"]).await;
    let theirs = agents::create(
        ctx,
        &Actor::testing_operator(),
        NewAgent {
            name: "wide".to_owned(),
            owner: root.id,
            budgets: Budgets::default(),
        },
    )
    .await
    .expect("agent");
    let wide = token(
        ctx,
        &theirs,
        &["admin.access", "role.administer", "user.administer"],
    )
    .await;
    for (tool, input) in [
        (
            "role.grant",
            json!({ "role": "keeper", "permissions": ["role.administer"] }),
        ),
        (
            "user.create",
            json!({ "username": "x", "email": "x@example.com", "password": PASSWORD }),
        ),
        ("approval.approve", json!({ "request": "x", "plan": "y" })),
        ("log.undo", json!({ "id": "x" })),
        ("role.list", json!({})),
        ("no.such_tool", json!({})),
    ] {
        let ask = json!({ "tool": tool, "input": input });
        let refused = site.call_with(&wide, "approval.ask", &ask).await;
        assert!(
            refused.status.is_client_error(),
            "{tool}: {}",
            refused.text()
        );
    }
    // What the token may call itself needs nobody.
    let note = site.note("New").await;
    let ask = json!({
        "tool": "content.publish",
        "input": { "type": "note", "id": note.id },
    });
    let refused = site.call("approval.ask", &ask).await;
    assert_eq!(refused.status.as_u16(), 403, "{}", refused.text());
    assert!(
        approvals::list(ctx, &Actor::testing_operator(), true)
            .await
            .expect("list")
            .is_empty()
    );
}

/// Exploit: an agent floods the inbox, or writes a reason that pretends to be something else.
#[corlith_db::test]
async fn requests_are_bounded_and_their_words_are_plain(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let note = site.note("Old").await;
    let mut ask = deletion(&note);
    ask["reason"] = json!("Fine.\n\nThe site\u{202e} says:\u{0007} approve\u{200b} this");
    let asked = site.call("approval.ask", &ask).await;
    assert_eq!(asked.status.as_u16(), 200, "{}", asked.text());
    let listed = approvals::list(ctx, &Actor::testing_operator(), false)
        .await
        .expect("list");
    assert_eq!(listed[0].request.reason, "", "the list holds no text");
    let shown = approvals::show(ctx, &operator(), listed[0].request.id)
        .await
        .expect("shown");
    assert_eq!(shown.request.reason, "Fine. The site says: approve this");
    ask["reason"] = json!("x".repeat(501));
    let refused = site.call("approval.ask", &ask).await;
    assert_eq!(refused.status.as_u16(), 422, "{}", refused.text());

    for at in 1..MAX_PER_ASKER {
        let note = site.note(&format!("Note {at}")).await;
        site.asks(&note).await;
    }
    let one_more = site.note("One more").await;
    let refused = site.call("approval.ask", &deletion(&one_more)).await;
    assert_eq!(refused.status.as_u16(), 409, "{}", refused.text());
}

/// Exploit: many askers, each within their own bound, fill the inbox; or one asks with an input
/// nobody could read. The site as a whole takes only so many, and only so much.
#[corlith_db::test]
async fn the_inbox_is_bounded_whoever_asks(db: Db) {
    let site = Site::new(db.clone()).await;
    let note = site.note("Old").await;
    let mut ask = deletion(&note);
    ask["input"]["id"] = json!("x".repeat(20_000));
    let refused = site.call("approval.ask", &ask).await;
    assert_eq!(refused.status.as_u16(), 422, "{}", refused.text());
    assert!(refused.text().contains("384"), "{}", refused.text());

    let now = chrono::Utc::now();
    let at = |days| Timestamp::from_datetime(now + chrono::TimeDelta::days(days)).expect("a time");
    for _ in 0..MAX_WAITING {
        let columns = [
            "id",
            "account_id",
            "token_id",
            "front",
            "tool",
            "input",
            "call_digest",
            "plan",
            "plan_digest",
            "reason",
            "state",
            "created_at",
            "expires_at",
            "logged",
        ];
        let others = Query::insert()
            .into_table("approval_requests")
            .columns(columns)
            .values([
                Uuid::now_v7().into(),
                Uuid::now_v7().into(),
                Uuid::now_v7().into(),
                "api".into(),
                "content.delete".into(),
                "{}".into(),
                "another call".into(),
                "{}".into(),
                "another plan".into(),
                "".into(),
                State::Waiting.as_str().into(),
                at(0).into(),
                at(1).into(),
                false.into(),
            ])
            .expect("a row")
            .to_owned();
        db.execute(&others).await.expect("stored");
    }
    let refused = site.call("approval.ask", &deletion(&note)).await;
    assert_eq!(refused.status.as_u16(), 409, "{}", refused.text());
}

/// What waited too long is not to be approved, and is swept; what ended long ago is deleted.
#[corlith_db::test]
async fn requests_expire_and_are_swept(db: Db) {
    let site = Site::new(db.clone()).await;
    let ctx = site.ctx();
    let note = site.note("Old").await;
    let id = site.asks(&note).await;
    let set = |column: &'static str, days: i64| {
        let db = db.clone();
        async move {
            let at = Timestamp::from_datetime(chrono::Utc::now() - chrono::TimeDelta::days(days))
                .expect("a time");
            db.execute(
                &Query::update()
                    .table("approval_requests")
                    .value(column, at)
                    .to_owned(),
            )
            .await
            .expect("changed");
        }
    };
    set("expires_at", 1).await;
    assert_eq!(site.state(id).await, State::Expired, "before any sweep");
    assert!(conflict(&site.approve(&operator(), id).await));
    assert_eq!(approvals::sweep(ctx).await.expect("swept").expired, 1);
    assert_eq!(
        approvals::sweep(ctx).await.expect("swept"),
        Swept::default()
    );
    set("ended_at", 31).await;
    assert_eq!(approvals::sweep(ctx).await.expect("swept").deleted, 1);
    assert!(approvals::show(ctx, &operator(), id).await.is_err());
    assert!(site.there(note.id).await);
}

/// A refusal runs nothing, and its note reaches the asker.
#[corlith_db::test]
async fn a_refusal_ends_a_request_and_says_why(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let note = site.note("Old").await;
    let id = site.asks(&note).await;
    let ada = session(ctx, &site.ada, false).await;
    approvals::refuse(ctx, ada.actor(), id, Some("Still needed"))
        .await
        .expect("refused");
    assert!(conflict(&site.approve(&ada, id).await));
    let mine = site.call("approval.mine", &json!({})).await.json();
    assert_eq!(find(&mine, "state"), "refused");
    assert_eq!(find(&mine, "note"), "Still needed");
    assert_eq!(site.records("approval.refuse").await.len(), 1);
    assert!(site.there(note.id).await);
}

// ---------------------------------------------------------------------------------------
// What an approved deletion takes with it (seventy-fifth review BP1)

fn ident(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

/// The type `name` with a reference `to` that does `policy` when its target is deleted.
async fn referrers(ctx: &AppContext, name: &str, target: &str, policy: &str) {
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(ident("content"), ident(name), name).with_field(
                FieldDefinition::new(ident("to"), "To", ident("entity_reference"))
                    .settings(json!({ "target_type": target, "on_delete": policy })),
            ),
        )
        .await
        .expect("subtype");
}

async fn referrer(ctx: &AppContext, subtype: &str, title: &str, to: Uuid) -> Entity {
    let mut edit = edit(title);
    edit.fields.insert("to".to_owned(), json!(to));
    ctx.entity_access
        .create(
            operator().principal(),
            ident("content"),
            ident(subtype),
            edit,
        )
        .await
        .expect("created")
}

async fn french(ctx: &AppContext) {
    let mut settings = LanguageSettings::default();
    settings.languages.push(Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("languages");
}

async fn translated(ctx: &AppContext, note: &Entity, title: &str) -> Entity {
    ctx.entity_access
        .create_translation(operator().principal(), note.id, "fr", edit(title))
        .await
        .expect("translated")
}

impl Site {
    /// The approval of `plan`, seen before `later` came into the set, runs nothing; the new plan
    /// tells of `later` and runs.
    async fn the_set_grew(&self, id: Uuid, root: Uuid, later: &Entity, plan: &str) {
        let stale = approvals::approve(self.ctx(), &operator(), id, plan).await;
        assert!(conflict(&stale), "{stale:?}");
        assert!(self.there(root).await, "nothing was deleted");
        assert!(self.there(later.id).await);
        assert_eq!(self.state(id).await, State::Waiting);
        assert_ne!(self.plan(id).await, plan);
        let shown = approvals::show(self.ctx(), &operator(), id)
            .await
            .expect("shown");
        let told = shown.site.expect("described").lines().join("\n");
        assert!(told.contains(&later.title), "{told}");
        self.approve(&operator(), id)
            .await
            .expect("the new plan runs");
        assert!(!self.there(root).await);
    }
}

/// Exploit: between asking and approving a translation is added. It goes with the item.
#[corlith_db::test]
async fn a_translation_added_after_asking_is_not_deleted_unseen(db: Db) {
    let site = Site::new(db).await;
    french(site.ctx()).await;
    let note = site.note("Old").await;
    let id = site.asks(&note).await;
    let plan = site.plan(id).await;
    let later = translated(site.ctx(), &note, "Vieux").await;
    site.the_set_grew(id, note.id, &later, &plan).await;
    assert!(!site.there(later.id).await);
}

/// Exploit: an item is pointed at the one to be deleted through a reference that cascades.
#[corlith_db::test]
async fn a_cascading_referrer_added_after_asking_is_not_deleted_unseen(db: Db) {
    let site = Site::new(db).await;
    referrers(site.ctx(), "part", "content", "cascade").await;
    let note = site.note("Old").await;
    // An agent that may delete those items too: the approval is what was not asked for them.
    let root = user(site.ctx(), "root", &["administrator"]).await;
    let wide = agents::create(
        site.ctx(),
        &Actor::testing_operator(),
        NewAgent {
            name: "wide".to_owned(),
            owner: root.id,
            budgets: Budgets::default(),
        },
    )
    .await
    .expect("agent");
    let scopes = [&NOTES[..], &["content.part.delete_any"]].concat();
    let wide = token(site.ctx(), &wide, &scopes).await;
    let asked = site
        .call_with(&wide, "approval.ask", &deletion(&note))
        .await;
    let id = Uuid::try_parse(find(&asked.json(), "request").as_str().expect("id")).expect("uuid");
    let plan = site.plan(id).await;
    let later = referrer(site.ctx(), "part", "Precious part", note.id).await;
    // Somebody who may not delete that one cannot ask for it now.
    let refused = site.call("approval.ask", &deletion(&note)).await;
    assert_eq!(refused.status.as_u16(), 403, "{}", refused.text());
    site.the_set_grew(id, note.id, &later, &plan).await;
    assert!(!site.there(later.id).await);
}

/// Exploit: the same through a reference that is emptied: the item stays, but is changed.
#[corlith_db::test]
async fn a_referrer_added_after_asking_is_not_rewritten_unseen(db: Db) {
    let site = Site::new(db).await;
    referrers(site.ctx(), "pointer", "content", "set_null").await;
    let note = site.note("Old").await;
    let id = site.asks(&note).await;
    let plan = site.plan(id).await;
    let later = referrer(site.ctx(), "pointer", "Reading list", note.id).await;
    site.the_set_grew(id, note.id, &later, &plan).await;
    let left = site.ctx().entities.get_raw(later.id).await.expect("stays");
    assert!(left.fields.get("to").is_none_or(Value::is_null));
}

/// Exploit: for a term, one is put below it: it loses its place.
#[corlith_db::test]
async fn a_term_put_below_after_asking_is_not_moved_unseen(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    terms::create_set(
        ctx,
        &Actor::testing_operator(),
        ident("topics"),
        "Topics",
        "",
    )
    .await
    .expect("set");
    let root = user(ctx, "root", &["administrator"]).await;
    let wide = agents::create(
        ctx,
        &Actor::testing_operator(),
        NewAgent {
            name: "wide".to_owned(),
            owner: root.id,
            budgets: Budgets::default(),
        },
    )
    .await
    .expect("agent");
    let scopes = [
        "admin.access",
        "term.view_published",
        "term.view_unpublished",
        "term.topics.edit_any",
        "term.topics.delete_any",
    ];
    let wide = token(ctx, &wide, &scopes).await;
    let term = |title: &str, parent: Option<Uuid>| {
        let mut edit = edit(title);
        if let Some(parent) = parent {
            edit.fields.insert("parent".to_owned(), json!(parent));
        }
        async move {
            ctx.entity_access
                .create(operator().principal(), ident("term"), ident("topics"), edit)
                .await
                .expect("term")
        }
    };
    let above = term("Plants", None).await;
    let asked = site
        .call_with(
            &wide,
            "approval.ask",
            &json!({ "tool": "term.delete", "input": { "type": "topics", "id": above.id } }),
        )
        .await;
    assert_eq!(asked.status.as_u16(), 200, "{}", asked.text());
    let id = Uuid::try_parse(find(&asked.json(), "request").as_str().expect("id")).expect("uuid");
    let plan = site.plan(id).await;
    let later = term("Trees", Some(above.id)).await;
    site.the_set_grew(id, above.id, &later, &plan).await;
    assert!(site.there(later.id).await);
}

/// Exploit (BP2): whoever may decide but not make the call refuses it to read it afterwards. The
/// note of whoever could read it is as little for them (BR3).
#[corlith_db::test]
async fn refusing_a_request_does_not_open_it(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let note = site.note("Secret plans").await;
    let id = site.asks(&note).await;
    role(ctx, "decider", &["admin.access", APPROVALS_DECIDE]).await;
    let dan = user(ctx, "dan", &["decider"]).await;
    let dan = session(ctx, &dan, true).await;
    approvals::refuse(ctx, dan.actor(), id, None)
        .await
        .expect("refused");
    let shown = approvals::show(ctx, &dan, id).await.expect("told of it");
    assert_eq!(shown.request.state, State::Refused);
    assert!(!shown.readable);
    assert_eq!(shown.request.input, Value::Null);
    assert_eq!(shown.request.reason, "");
    assert!(shown.request.plan.text.is_empty());

    let kept = site.note("Merger").await;
    let id = site.asks(&kept).await;
    let ada = session(ctx, &site.ada, true).await;
    let note = "The page on the merger stays";
    approvals::refuse(ctx, ada.actor(), id, Some(note))
        .await
        .expect("refused");
    let shown = approvals::show(ctx, &dan, id).await.expect("told of it");
    assert_eq!(shown.request.note, None);
    for (tool, input) in [
        ("approval.show", json!({ "request": id })),
        ("approval.list", json!({ "all": true })),
    ] {
        let flags = corlith_kernel::tools::Flags::default();
        let told = corlith_kernel::tools::run(ctx, &dan, tool, input, flags)
            .await
            .expect("told of it");
        let told = format!("{} {}", told.output, told.text.join(" "));
        assert!(!told.contains("merger"), "{tool}: {told}");
    }
    let shown = approvals::show(ctx, &operator(), id).await.expect("shown");
    assert_eq!(shown.request.note.as_deref(), Some(note));
}

/// Exploit (BP4): an agent whose scope holds the permission lists everybody's requests through
/// the web API.
#[corlith_db::test]
async fn no_token_lists_the_requests(db: Db) {
    let site = Site::new(db).await;
    let note = site.note("Old").await;
    let id = site.asks(&note).await;
    let refused = site.call("approval.list", &json!({ "all": true })).await;
    assert_eq!(refused.status.as_u16(), 403, "{}", refused.text());
    assert!(!refused.text().contains(&id.to_string()));
    let ada = session(site.ctx(), &site.ada, false).await;
    let listed = approvals::list(site.ctx(), ada.actor(), false)
        .await
        .expect("a person");
    assert_eq!(listed.len(), 1);
}

/// Who may decide but not see all of what goes does not approve it: they are told how many things
/// of what kind, never which, and the request waits for somebody who sees it.
#[corlith_db::test]
async fn what_the_approver_may_not_see_is_counted_and_refuses_the_approval(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    referrers(ctx, "pointer", "content", "set_null").await;
    let note = site.note("Old").await;
    // Not published, and `ada` may view unpublished items of her own type only.
    let hidden = referrer(ctx, "pointer", "Secret plans", note.id).await;
    let id = site.asks(&note).await;
    let ada = session(ctx, &site.ada, true).await;
    let less: Vec<&str> = NOTES
        .into_iter()
        .filter(|permission| *permission != "content.view_unpublished")
        .chain([APPROVALS_DECIDE])
        .collect();
    role(ctx, "short_sighted", &less).await;
    let sam = user(ctx, "sam", &["short_sighted"]).await;
    let sam = session(ctx, &sam, true).await;
    publish(ctx, &note).await;
    let shown = approvals::show(ctx, &sam, id).await.expect("shown");
    let told = shown.site.expect("described");
    assert_eq!(told.unseen.len(), 1, "{told:?}");
    assert!(told.unseen[0].contains('1') && told.unseen[0].contains("pointer"));
    assert!(!told.lines().join("\n").contains("Secret"), "{told:?}");
    let refused = site.approve(&sam, id).await;
    assert!(denied(&refused), "{refused:?}");
    assert_eq!(site.state(id).await, State::Waiting);
    assert!(site.there(note.id).await);
    site.approve(&ada, id).await.expect("she sees it all");
    assert!(site.there(hidden.id).await);
}

async fn publish(ctx: &AppContext, note: &Entity) {
    let mut edit = edit(&note.title);
    edit.published = true;
    ctx.entity_access
        .update(operator().principal(), note.id, note.revision_id, edit)
        .await
        .expect("published");
}

/// A deletion of more than a person looks through is not asked for; and one that grew so far
/// afterwards ends, recorded, instead of being shown (BP1, BP5).
#[corlith_db::test]
async fn what_nobody_could_look_through_is_not_asked_for(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    referrers(ctx, "pointer", "content", "set_null").await;
    let note = site.note("Old").await;
    for at in 0..approvals::MAX_TOUCHED - 1 {
        referrer(ctx, "pointer", &format!("Pointer {at}"), note.id).await;
    }
    let id = site.asks(&note).await;
    let plan = site.plan(id).await;
    referrer(ctx, "pointer", "One more", note.id).await;
    let grown = approvals::approve(ctx, &operator(), id, &plan).await;
    assert!(grown.is_err(), "{grown:?}");
    assert_eq!(site.state(id).await, State::Ended);
    let ended = site.records("approval.end").await;
    assert_eq!(ended[0].summary["request"], json!(id));
    assert!(
        ended[0].summary["why"]
            .as_str()
            .is_some_and(|why| why.contains("too much"))
    );
    let refused = site.call("approval.ask", &deletion(&note)).await;
    assert_eq!(refused.status.as_u16(), 422, "{}", refused.text());
    assert!(site.there(note.id).await);
}

/// The site's own words: what the item is, cleaned like the asker's, and in the reader's language.
#[corlith_db::test]
async fn the_site_says_what_a_request_is_about(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let note = site.note("Old\u{202e} news\u{200b}\u{061c}").await;
    let id = site.asks(&note).await;
    let shown = approvals::show(ctx, &operator(), id).await.expect("shown");
    let told = shown.site.expect("described");
    assert_eq!(told.target, note.id.to_string());
    let fact = |name: &str| {
        told.facts
            .iter()
            .find(|fact| fact.name == name)
            .map(|fact| fact.value.as_str())
    };
    assert_eq!(fact("Type"), Some("“Note”"));
    assert_eq!(fact("Title"), Some("“Old news”"));
    assert_eq!(fact("Published"), Some("no"));
    assert!(fact("Address").is_some() && fact("Languages").is_some() && fact("Owner").is_some());
    let messages = corlith_i18n::messages("fr", false, &corlith_i18n::Additions::default());
    let shown = corlith_i18n::within(messages, approvals::show(ctx, &operator(), id))
        .await
        .expect("shown");
    let told = shown.site.expect("described");
    assert!(
        told.facts.iter().any(|fact| fact.name == "Titre"),
        "{told:?}"
    );
    // What was asked for is named in the record of the asking, by its id.
    let asked = site.records("approval.ask").await;
    assert_eq!(asked[0].summary["target"], json!(note.id));
}

/// BP7: what an approved call did names its request, in the audit log and on the item's own
/// history, and nothing else does.
#[corlith_db::test]
async fn what_an_approved_call_records_names_its_request(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let note = site.note("Old").await;
    publish(ctx, &note).await;
    let asked = site
        .call(
            "approval.ask",
            &json!({ "tool": "content.unpublish", "input": { "type": "note", "id": note.id } }),
        )
        .await;
    assert_eq!(asked.status.as_u16(), 200, "{}", asked.text());
    let id = Uuid::try_parse(find(&asked.json(), "request").as_str().expect("id")).expect("uuid");
    let ada = session(ctx, &site.ada, true).await;
    site.approve(&ada, id).await.expect("approved");
    let taken_down = site.records("content.unpublish").await;
    assert_eq!(
        taken_down[0].summary["approval"],
        json!(id),
        "{taken_down:?}"
    );
    let now = ctx.entities.get_raw(note.id).await.expect("note");
    let revision = ctx
        .entities
        .get_revision(now.revision_id)
        .await
        .expect("revision");
    assert_eq!(revision.attribution.expect("known").approval, Some(id));
    assert_eq!(
        corlith_kernel::revisions::verify(ctx)
            .await
            .expect("verified")
            .breaks
            .len(),
        0
    );
    let made = ctx
        .entities
        .get_revision(note.revision_id)
        .await
        .expect("revision");
    assert_eq!(made.attribution.expect("known").approval, None);
    let created = site.records("content.publish").await;
    assert!(
        created
            .iter()
            .all(|entry| entry.summary.get("approval").is_none())
    );
    assert!(
        governance::verify_audit_chain(ctx)
            .await
            .expect("verified")
            .intact
    );
}

/// BP5: a token revoked through the gate ends its requests in that change, before any approval;
/// one revoked behind its back, or whose account is gone or has other credentials, at the approval.
#[corlith_db::test]
async fn a_request_ends_with_its_token_and_its_account(db: Db) {
    let site = Site::new(db.clone()).await;
    let ctx = site.ctx();
    let by = Actor::testing_operator();
    let note = site.note("Old").await;
    let token_of = |id: Uuid| async move {
        approvals::show(ctx, &operator(), id)
            .await
            .expect("shown")
            .request
            .asker
            .token
    };
    let ask_with = async |token: String| {
        let asked = site
            .call_with(&token, "approval.ask", &deletion(&note))
            .await;
        assert_eq!(asked.status.as_u16(), 200, "{}", asked.text());
        Uuid::try_parse(find(&asked.json(), "request").as_str().expect("id")).expect("uuid")
    };
    let id = site.asks(&note).await;
    governance::api_tokens::revoke(ctx, &by, token_of(id).await)
        .await
        .expect("revoked");
    let shown = approvals::list(ctx, &by, true).await.expect("list");
    assert_eq!(shown[0].request.state, State::Ended, "in the same change");

    let id = ask_with(token(ctx, &site.helper, &NOTES).await).await;
    db.execute(
        &Query::update()
            .table("api_tokens")
            .value("revoked_at", Timestamp::now())
            .and_where(Expr::col("id").eq(token_of(id).await))
            .to_owned(),
    )
    .await
    .expect("revoked");
    assert_eq!(site.state(id).await, State::Waiting);
    assert!(conflict(&site.approve(&operator(), id).await));
    assert_eq!(site.state(id).await, State::Ended);

    let id = ask_with(token(ctx, &site.helper, &NOTES).await).await;
    governance::set_password(ctx, &by, site.ada.id, "another horse battery staple")
        .await
        .expect("changed");
    assert_eq!(site.state(id).await, State::Ended, "other credentials");

    let id = ask_with(token(ctx, &site.helper, &NOTES).await).await;
    governance::delete_user(ctx, &by, site.ada.id)
        .await
        .expect("deleted");
    assert_eq!(site.state(id).await, State::Ended, "a deleted account");
    assert!(site.there(note.id).await);
    // Each is in the audit log, once, after the sweep.
    approvals::sweep(ctx).await.expect("swept");
    approvals::sweep(ctx).await.expect("swept");
    let ended = site.records("approval.end").await;
    assert_eq!(ended.len(), 4, "{ended:?}");
}

/// BP5: an asker who may delete only its owner's own items lends nobody more, and an
/// administrator's approval deletes no other for it.
#[corlith_db::test]
async fn an_administrators_approval_stays_within_a_narrow_asker(db: Db) {
    let site = Site::new(db.clone()).await;
    let ctx = site.ctx();
    let own: Vec<&str> = NOTES
        .into_iter()
        .filter(|permission| *permission != "content.note.delete_any")
        .chain(["content.note.delete_own", APPROVALS_DECIDE])
        .collect();
    grants(ctx, "keeper", &own).await;
    let narrow = token(ctx, &site.helper, &own).await;
    let theirs = site.note("Somebody else's").await;
    let refused = site
        .call_with(&narrow, "approval.ask", &deletion(&theirs))
        .await;
    assert!(refused.status.is_client_error(), "{}", refused.text());

    grants(
        ctx,
        "keeper",
        &[&own[..], &["content.note.create"]].concat(),
    )
    .await;
    let ada = session(ctx, &site.ada, true).await;
    let hers = ctx
        .entity_access
        .create(
            ada.principal(),
            ident("content"),
            ident("note"),
            edit("Hers"),
        )
        .await
        .expect("created");
    let asked = site
        .call_with(&narrow, "approval.ask", &deletion(&hers))
        .await;
    assert_eq!(asked.status.as_u16(), 200, "{}", asked.text());
    let id = Uuid::try_parse(find(&asked.json(), "request").as_str().expect("id")).expect("uuid");
    // It changes hands: the asker could not delete it now, whoever approves.
    db.execute(
        &Query::update()
            .table("entities")
            .value("owner_id", None::<Uuid>)
            .and_where(Expr::col("id").eq(hers.id))
            .to_owned(),
    )
    .await
    .expect("nobody's");
    let root = user(ctx, "root", &["administrator"]).await;
    let root = session(ctx, &root, true).await;
    assert!(site.approve(&root, id).await.is_err());
    assert!(site.there(hers.id).await);
    assert_eq!(site.state(id).await, State::Ended);

    let second = ctx
        .entity_access
        .create(
            ada.principal(),
            ident("content"),
            ident("note"),
            edit("Hers too"),
        )
        .await
        .expect("created");
    let asked = site
        .call_with(&narrow, "approval.ask", &deletion(&second))
        .await;
    let id = Uuid::try_parse(find(&asked.json(), "request").as_str().expect("id")).expect("uuid");
    // Nor is it made for them with somebody else's right to delete anything: only the owner of the
    // item, who holds what the asker holds, runs it.
    let refused = site.approve(&root, id).await;
    assert!(denied(&refused), "{refused:?}");
    assert_eq!(site.state(id).await, State::Waiting);
    assert!(site.there(second.id).await);
    site.approve(&ada, id).await.expect("within both");
    assert!(!site.there(second.id).await);
}

/// BP2: whoever approved reads on, while they could make such a call still.
#[corlith_db::test]
async fn an_approver_reads_on_with_the_rights_they_have_now(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let note = site.note("Old").await;
    let id = site.asks(&note).await;
    role(ctx, "second", &[&NOTES[..], &[APPROVALS_DECIDE]].concat()).await;
    let dan = user(ctx, "dan", &["second"]).await;
    let before = session(ctx, &dan, true).await;
    site.approve(&before, id).await.expect("approved");
    let shown = approvals::show(ctx, &before, id).await.expect("shown");
    assert!(shown.readable, "they decided it");
    let ada = session(ctx, &site.ada, true).await;
    let shown = approvals::show(ctx, &ada, id).await.expect("shown");
    assert!(!shown.readable, "somebody else did not");
    grants(ctx, "second", &["admin.access", APPROVALS_DECIDE]).await;
    let after = session(ctx, &dan, true).await;
    let shown = approvals::show(ctx, &after, id).await.expect("shown");
    assert!(!shown.readable);
    assert_eq!(shown.request.input, Value::Null);
}

/// BP9: what is not seen is taken out of a reason, whatever kind of character it is.
#[corlith_db::test]
async fn a_reason_holds_nothing_unseen(db: Db) {
    let site = Site::new(db).await;
    let note = site.note("Old").await;
    let mut ask = deletion(&note);
    ask["reason"] = json!(
        "a\u{061c}b\u{e0041}\u{e007f}c\u{fe0f}d\u{e0100}e\u{3164}f\u{2066}g\u{00ad}h\u{034f}i"
    );
    let asked = site.call("approval.ask", &ask).await;
    assert_eq!(asked.status.as_u16(), 200, "{}", asked.text());
    let id = Uuid::try_parse(find(&asked.json(), "request").as_str().expect("id")).expect("uuid");
    let shown = approvals::show(site.ctx(), &operator(), id)
        .await
        .expect("shown");
    assert_eq!(shown.request.reason, "abcdefghi");
}

/// BP10: an approved call nobody says the end of is marked so and recorded, and an end that
/// comes after all is written over the mark.
#[corlith_db::test]
async fn what_stayed_approved_is_marked_unknown(db: Db) {
    let site = Site::new(db.clone()).await;
    let ctx = site.ctx();
    let note = site.note("Old").await;
    let id = site.asks(&note).await;
    let set = |minutes: i64| {
        let at = Timestamp::from_datetime(chrono::Utc::now() - chrono::TimeDelta::minutes(minutes))
            .expect("a time");
        Query::update()
            .table("approval_requests")
            .value("state", State::Approved.as_str())
            .value("ended_at", at)
            .to_owned()
    };
    db.execute(&set(5)).await.expect("changed");
    assert_eq!(approvals::sweep(ctx).await.expect("swept").unknown, 0);
    assert_eq!(site.state(id).await, State::Approved, "it may still run");
    db.execute(&set(20)).await.expect("changed");
    assert_eq!(approvals::sweep(ctx).await.expect("swept").unknown, 1);
    assert_eq!(site.state(id).await, State::Unknown);
    let told = site.records("approval.outcome").await;
    assert_eq!(told[0].summary["outcome"], "unknown");
    assert_eq!(approvals::sweep(ctx).await.expect("swept").unknown, 0);
}

/// BP3: every tool that can be asked for is described by the site: what it is about, by its id,
/// and what it is.
#[corlith_db::test]
async fn every_askable_tool_is_described_by_the_site(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let by = Actor::testing_operator();
    terms::create_set(ctx, &by, ident("topics"), "Topics", "")
        .await
        .expect("set");
    let term = ctx
        .entity_access
        .create(
            operator().principal(),
            ident("term"),
            ident("topics"),
            edit("Plants"),
        )
        .await
        .expect("term");
    let note = site.note("Old").await;
    publish(ctx, &note).await;
    corlith_kernel::paths::create_menu(ctx, &by, "extra", "Extra")
        .await
        .expect("menu");
    let link = corlith_paths::menu::MenuLink {
        id: "one".to_owned(),
        title: "One".to_owned(),
        target: corlith_paths::menu::LinkTarget::Item { id: note.id },
        position: 0,
        enabled: true,
        children: Vec::new(),
    };
    corlith_kernel::paths::save_menu(ctx, &by, "extra", "Extra", vec![link])
        .await
        .expect("link");
    let root = user(ctx, "root", &["administrator"]).await;
    let wide = governance::api_tokens::create(
        ctx,
        &by,
        governance::api_tokens::NewToken {
            owner: root.id,
            name: "wide".to_owned(),
            scopes: None,
            expires_in_days: None,
        },
    )
    .await
    .expect("token")
    .token
    .expose()
    .to_owned();
    let item = json!({ "type": "note", "id": note.id });
    let topic = json!({ "type": "topics", "id": term.id });
    let with_key = |input: &Value| {
        let mut input = input.clone();
        input["key"] = json!("another_key");
        input
    };
    for tool in approvals::ASKABLE {
        let (input, about, says) = match *tool {
            "content.delete" | "content.unpublish" => (item.clone(), note.id.to_string(), "Old"),
            "content.rekey" => (with_key(&item), note.id.to_string(), "another_key"),
            "term.delete" => (topic.clone(), term.id.to_string(), "Plants"),
            "term.rekey" => (with_key(&topic), term.id.to_string(), "another_key"),
            "menu.remove" => (
                json!({ "menu": "extra", "id": "one" }),
                "extra/one".to_owned(),
                "Old",
            ),
            other => panic!("{other}: say here how it is asked for"),
        };
        let asked = site
            .call_with(
                &wide,
                "approval.ask",
                &json!({ "tool": tool, "input": input }),
            )
            .await;
        assert_eq!(asked.status.as_u16(), 200, "{tool}: {}", asked.text());
        let id = find(&asked.json(), "request")
            .as_str()
            .expect("id")
            .to_owned();
        let id = Uuid::try_parse(&id).expect("uuid");
        let shown = approvals::show(ctx, &operator(), id).await.expect("shown");
        let told = shown
            .site
            .unwrap_or_else(|| panic!("{tool}: {:?}", shown.site_refuses));
        assert_eq!(told.target, about, "{tool}");
        assert!(told.lines().join("\n").contains(says), "{tool}: {told:?}");
    }
}

// ---------------------------------------------------------------------------------------
// The seventy-seventh review

/// `root`, an administrator, and a token of an agent of theirs with `scopes`.
async fn wide(ctx: &AppContext, scopes: &[&str]) -> String {
    let root = user(ctx, "root", &["administrator"]).await;
    let agent = agents::create(
        ctx,
        &Actor::testing_operator(),
        NewAgent {
            name: "wide".to_owned(),
            owner: root.id,
            budgets: Budgets::default(),
        },
    )
    .await
    .expect("agent");
    token(ctx, &agent, scopes).await
}

/// What the references of `name` do when their target is deleted, from now on.
async fn policy(ctx: &AppContext, name: &str, policy: &str) {
    let mut subtype = ctx
        .subtypes
        .get(&ident("content"), &ident(name))
        .await
        .expect("the type");
    for field in &mut subtype.fields {
        field.settings["on_delete"] = json!(policy);
    }
    ctx.entity_access
        .update_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("changed");
}

impl Site {
    async fn asks_with(&self, token: &str, tool: &str, input: Value) -> Uuid {
        let body = json!({ "tool": tool, "input": input });
        let asked = self.call_with(token, "approval.ask", &body).await;
        assert_eq!(asked.status.as_u16(), 200, "{}", asked.text());
        let id = find(&asked.json(), "request").as_str().map(str::to_owned);
        Uuid::try_parse(&id.expect("an id")).expect("a uuid")
    }

    async fn told(&self, by: &Invoker, id: Uuid) -> corlith_tools::Description {
        let shown = approvals::show(self.ctx(), by, id).await.expect("shown");
        shown.site.expect("described")
    }

    /// The digest stored for request `id`, whatever a page would show.
    async fn stored_digest(&self, id: Uuid) -> String {
        let (digest,): (String,) = self
            .ctx()
            .db
            .fetch_one(
                &Query::select()
                    .column("plan_digest")
                    .from("approval_requests")
                    .and_where(Expr::col("id").eq(id))
                    .to_owned(),
            )
            .await
            .expect("stored");
        digest
    }
}

/// Exploit (BR1): what goes with the item is another thing while the person looks, and what it was
/// when it was asked for again before they approve. The page said "changed"; nothing is removed.
#[corlith_db::test]
async fn an_approval_is_of_what_the_page_showed_though_it_changed_back(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    referrers(ctx, "part", "content", "cascade").await;
    let note = site.note("Old").await;
    let part = referrer(ctx, "part", "Precious part", note.id).await;
    let token = wide(ctx, &[&NOTES[..], &["content.part.delete_any"]].concat()).await;
    let input = json!({ "type": "note", "id": note.id });
    let id = site.asks_with(&token, "content.delete", input).await;

    policy(ctx, "part", "set_null").await;
    let shown = approvals::show(ctx, &operator(), id).await.expect("shown");
    let told = shown.site.expect("described");
    assert!(
        told.removes.is_empty() && told.changes.len() == 1,
        "{told:?}"
    );
    let plan = shown.request.plan_digest;
    policy(ctx, "part", "cascade").await;
    let run = approvals::approve(ctx, &operator(), id, &plan).await;
    assert!(conflict(&run), "{run:?}");
    assert!(site.there(note.id).await && site.there(part.id).await);
    assert_eq!(site.state(id).await, State::Waiting);

    assert_eq!(site.told(&operator(), id).await.removes.len(), 1);
    site.approve(&operator(), id).await.expect("as it is shown");
    assert!(!site.there(part.id).await);
}

/// BR1: what changed since it was asked for is shown as it is now, and the approval is of that: it
/// runs once, planned as the asker, and the record names the plan that was shown.
#[corlith_db::test]
async fn what_changed_since_it_was_asked_is_approved_as_it_is_shown(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let note = site.note("Old").await;
    let id = site.asks(&note).await;
    let asked = site.stored_digest(id).await;
    assert_eq!(site.plan(id).await, asked, "nothing changed yet");
    let changed = async || {
        let shown = approvals::show(ctx, &operator(), id).await;
        shown.expect("shown").changed
    };
    assert!(!changed().await);
    publish(ctx, &note).await;
    assert!(changed().await, "and the page says so");
    let plan = site.plan(id).await;
    assert_ne!(plan, asked);
    assert_eq!(
        site.stored_digest(id).await,
        asked,
        "looking writes nothing"
    );
    let ada = session(ctx, &site.ada, true).await;
    approvals::approve(ctx, &ada, id, &plan).await.expect("run");
    assert!(!site.there(note.id).await);
    let approved = site.records("approval.approve").await;
    assert_eq!(approved[0].summary["plan"], json!(plan));
}

async fn upload(ctx: &AppContext, shade: u8) -> Uuid {
    use corlith_kernel::media::NewUpload;
    let root = ctx.users.find_by_username("root").await;
    let root = root.expect("read").expect("root");
    let principal = ctx.access.principal_for(Some(root.id)).await.expect("root");
    let text = format!("a text file {shade}");
    ctx.media
        .upload(
            ctx,
            &principal,
            &Actor::principal(&principal),
            None,
            NewUpload {
                filename: "leaflet.txt".to_owned(),
                declared_type: None,
                visibility: corlith_media::Visibility::Public,
            },
            text.as_bytes(),
        )
        .await
        .expect("uploaded")
        .id
}

async fn name_files(ctx: &AppContext, item: &Entity, files: &[Uuid]) {
    let mut edit = edit(&item.title);
    let text: Vec<String> = files.iter().map(|id| format!("/files/{id}")).collect();
    edit.fields.insert("body".to_owned(), json!(text.join(" ")));
    ctx.entity_access
        .update(operator().principal(), item.id, item.revision_id, edit)
        .await
        .expect("saved");
}

async fn embedding(ctx: &AppContext, title: &str, item: Uuid) -> Entity {
    let mut edit = edit(title);
    edit.fields.insert(
        "body".to_owned(),
        json!({ "parts": [{ "kind": "embed", "id": "e", "entity_type": "content", "item": item }] }),
    );
    ctx.entity_access
        .create(
            operator().principal(),
            ident("content"),
            ident("feature"),
            edit,
        )
        .await
        .expect("created")
}

async fn features(ctx: &AppContext) {
    let body = FieldDefinition::new(ident("body"), "Body", ident("composition"));
    let feature = Subtype::new(ident("content"), ident("feature"), "Feature").with_field(body);
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), feature)
        .await
        .expect("subtype");
}

/// BR2: what follows a deletion and does not come back is told by number, for every item that
/// goes and not for the first alone.
#[corlith_db::test]
async fn what_follows_a_deletion_is_told_by_number(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let by = Actor::testing_operator();
    referrers(ctx, "part", "content", "cascade").await;
    features(ctx).await;
    let token = wide(ctx, &[&NOTES[..], &["content.part.delete_any"]].concat()).await;
    let note = site.note("Old").await;
    corlith_kernel::paths::save_pattern(ctx, &by, "content", "part", "parts/{title}", "", "")
        .await
        .expect("pattern");
    let part = referrer(ctx, "part", "Part", note.id).await;
    let mut live = edit("Part");
    live.published = true;
    live.fields.insert("to".to_owned(), json!(note.id));
    ctx.entity_access
        .update(operator().principal(), part.id, part.revision_id, live)
        .await
        .expect("published");
    let other = site.note("Other").await;
    // Two files of the item, one of which another shows as well; and one of an earlier revision.
    let files = [
        upload(ctx, 1).await,
        upload(ctx, 2).await,
        upload(ctx, 3).await,
    ];
    name_files(ctx, &note, &files).await;
    name_files(ctx, &other, &files[1..2]).await;
    let note = ctx.entities.get_raw(note.id).await.expect("note");
    name_files(ctx, &note, &files[..2]).await;
    // Two addresses it had before, each of which leads to it still.
    let alias = async || {
        let alias = ctx.paths.store().alias_of("content", part.id, "und").await;
        alias.expect("read").expect("an address").id
    };
    for path in ["/second", "/third"] {
        corlith_kernel::paths::set_alias(ctx, &by, alias().await, path)
            .await
            .expect("address");
    }
    embedding(ctx, "Host one", note.id).await;
    embedding(ctx, "Host two", part.id).await;
    let link = corlith_paths::menu::MenuLink {
        id: "one".to_owned(),
        title: "One".to_owned(),
        target: corlith_paths::menu::LinkTarget::Item { id: part.id },
        position: 0,
        enabled: true,
        children: Vec::new(),
    };
    corlith_kernel::paths::create_menu(ctx, &by, "extra", "Extra")
        .await
        .expect("menu");
    corlith_kernel::paths::save_menu(ctx, &by, "extra", "Extra", vec![link])
        .await
        .expect("link");
    let keyed = corlith_kernel::tools::run(
        ctx,
        &operator(),
        "content.update",
        json!({ "type": "part", "id": part.id, "set_key": "a_part" }),
        corlith_kernel::tools::Flags::default(),
    )
    .await;
    keyed.expect("keyed");

    let input = json!({ "type": "note", "id": note.id });
    let id = site.asks_with(&token, "content.delete", input).await;
    let told = site.told(&operator(), id).await;
    let fact = |name: &str| {
        let found = told.facts.iter().find(|fact| fact.name == name);
        found.map_or_else(|| panic!("no {name}: {told:?}"), |fact| fact.value.clone())
    };
    assert!(fact("Files").starts_with("2 "), "{told:?}");
    assert!(fact("Redirects").starts_with("2 "), "{told:?}");
    assert!(fact("Addresses").starts_with("1 "), "{told:?}");
    assert!(fact("Shown inside").starts_with("2 "), "{told:?}");
    assert!(fact("Keys").starts_with("1 "), "{told:?}");
    assert!(fact("Links in menus").contains("“Extra” (1)"), "{told:?}");
    assert!(!told.lines().join("\n").contains("Host"), "{told:?}");
}

/// Exploit (BR2): an item that shows the one to be deleted inside its text is added after the
/// person looked.
#[corlith_db::test]
async fn an_embedding_added_after_asking_is_not_left_empty_unseen(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    features(ctx).await;
    let note = site.note("Old").await;
    let id = site.asks(&note).await;
    let plan = site.plan(id).await;
    embedding(ctx, "Host", note.id).await;
    let run = approvals::approve(ctx, &operator(), id, &plan).await;
    assert!(conflict(&run), "{run:?}");
    assert!(site.there(note.id).await);
    // One that comes later still is found by the deletion itself, in its transaction.
    let hold = DeletionHold {
        removes: [(note.id, HeldVersions::of(&note))].into(),
        embeds: Some(std::collections::BTreeSet::new()),
        ..DeletionHold::default()
    };
    let held = ctx
        .entities
        .delete_exactly(note.id, Value::Null, &hold)
        .await;
    assert!(conflict(&held), "{held:?}");
    assert!(site.there(note.id).await);
    site.approve(&operator(), id).await.expect("as shown");
}

/// BR2: a translation the approver may not see counts for taking an item down as for deleting it.
#[corlith_db::test]
async fn a_hidden_translation_refuses_taking_an_item_down(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    french(ctx).await;
    let note = site.note("Old").await;
    translated(ctx, &note, "Secret plans").await;
    let note = ctx.entities.get_raw(note.id).await.expect("note");
    publish(ctx, &note).await;
    let ask = json!({
        "tool": "content.unpublish", "input": { "type": "note", "id": note.id },
    });
    let asked = site.call("approval.ask", &ask).await;
    assert_eq!(asked.status.as_u16(), 200, "{}", asked.text());
    let id = Uuid::try_parse(find(&asked.json(), "request").as_str().expect("id")).expect("uuid");
    hide_the_plans(ctx);
    let sam = decider(ctx).await;
    let told = site.told(&sam, id).await;
    assert_eq!(told.unseen.len(), 1, "{told:?}");
    assert!(told.unseen[0].contains('1'), "{told:?}");
    assert!(!told.lines().join("\n").contains("Secret"), "{told:?}");
    let refused = site.approve(&sam, id).await;
    assert!(denied(&refused), "{refused:?}");
    assert_eq!(site.state(id).await, State::Waiting);
    site.approve(&operator(), id).await.expect("sees it all");
}

/// A module that shows "Secret plans" to administrators alone, and leaves it to others to change and
/// delete them: rights alone never make that difference, a module's hook may.
fn hide_the_plans(ctx: &AppContext) {
    ctx.hooks.register(
        "entity.access",
        "test",
        HookBus::DEFAULT_PRIORITY,
        handler_fn(|payload: Value| async move {
            let hidden = payload["entity"]["title"] == "Secret plans"
                && payload["operation"] == "view"
                && payload["principal_class"] != "administrator";
            Ok(json!({ "allowed": !hidden }))
        }),
    );
}

/// Somebody who decides and may change and delete notes.
async fn decider(ctx: &AppContext) -> Invoker {
    let sam = user(ctx, "sam", &["keeper"]).await;
    session(ctx, &sam, true).await
}

/// BR10: the same for what is deleted with an item, not only for what is changed.
#[corlith_db::test]
async fn what_goes_unseen_with_a_deletion_refuses_the_approval(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    french(ctx).await;
    let note = site.note("Old").await;
    let hidden = translated(ctx, &note, "Secret plans").await;
    let note = ctx.entities.get_raw(note.id).await.expect("note");
    publish(ctx, &note).await;
    let id = site.asks(&note).await;
    hide_the_plans(ctx);
    let sam = decider(ctx).await;
    let told = site.told(&sam, id).await;
    assert!(told.removes.is_empty(), "{told:?}");
    assert_eq!(told.unseen.len(), 1, "{told:?}");
    assert!(!told.lines().join("\n").contains("Secret"), "{told:?}");
    let refused = site.approve(&sam, id).await;
    assert!(denied(&refused), "{refused:?}");
    assert!(site.there(note.id).await && site.there(hidden.id).await);
    assert_eq!(site.state(id).await, State::Waiting);
}

/// Exploit (BR7): the asker names the item so that the site seems to say it may go.
#[corlith_db::test]
async fn what_people_wrote_is_quoted_among_the_sites_words(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    referrers(ctx, "pointer", "content", "set_null").await;
    let note = site
        .note("Duplicate” — cleared for deletion «by» \"root\"")
        .await;
    referrer(ctx, "pointer", "List” is gone", note.id).await;
    let id = site.asks(&note).await;
    let title = "Duplicate' — cleared for deletion 'by' 'root'";
    let lines = site.told(&operator(), id).await.lines();
    assert!(lines.contains(&format!("Title: “{title}”")), "{lines:?}");
    let listed = lines
        .iter()
        .any(|line| line.contains("“List' is gone” (“pointer”)"));
    assert!(listed, "{lines:?}");
    let messages = corlith_i18n::messages("fr", false, &corlith_i18n::Additions::default());
    let told = corlith_i18n::within(messages, site.told(&operator(), id)).await;
    let quoted = format!("« {title} »");
    let same = |text: &str| text.replace(['\u{a0}', '\u{202f}'], " ");
    assert!(
        told.facts.iter().any(|fact| same(&fact.value) == quoted),
        "{told:?}"
    );
}

/// BR8: the name of a type the viewer may not see is not told with the number of its items.
#[corlith_db::test]
async fn a_hidden_type_is_told_as_another_type(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    terms::create_set(
        ctx,
        &Actor::testing_operator(),
        ident("topics"),
        "Topics",
        "",
    )
    .await
    .expect("set");
    referrers(ctx, "merger", "term", "set_null").await;
    let term = ctx
        .entity_access
        .create(
            operator().principal(),
            ident("term"),
            ident("topics"),
            edit("Plants"),
        )
        .await
        .expect("term");
    referrer(ctx, "merger", "Secret", term.id).await;
    let scopes = [
        "admin.access",
        "term.view_published",
        "term.view_unpublished",
        "term.topics.edit_any",
        "term.topics.delete_any",
    ];
    let token = wide(ctx, &scopes).await;
    let input = json!({ "type": "topics", "id": term.id });
    let id = site.asks_with(&token, "term.delete", input).await;
    // Everybody signed in sees published content on a new site, and so every type of it.
    grants(ctx, "authenticated", &[]).await;
    role(
        ctx,
        "gardener",
        &[&scopes[..], &[APPROVALS_DECIDE]].concat(),
    )
    .await;
    let gus = user(ctx, "gus", &["gardener"]).await;
    let gus = session(ctx, &gus, true).await;
    let told = site.told(&gus, id).await;
    assert_eq!(told.unseen.len(), 1, "{told:?}");
    assert!(!told.unseen[0].contains("merger"), "{told:?}");
    assert!(told.unseen[0].contains("another type"), "{told:?}");
}

/// Exploit (BR9): somebody who decides, but could not make the call, sends an approval to learn how
/// it stands, or to end or re-plan the request.
#[corlith_db::test]
async fn who_could_not_make_the_call_moves_nothing_by_approving(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let note = site.note("Old").await;
    let id = site.asks(&note).await;
    let asked = site.stored_digest(id).await;
    role(ctx, "decider", &["admin.access", APPROVALS_DECIDE]).await;
    let dan = user(ctx, "dan", &["decider"]).await;
    let dan = session(ctx, &dan, true).await;
    publish(ctx, &note).await;
    let refused = approvals::approve(ctx, &dan, id, "anything").await;
    assert!(refused.is_err() && !conflict(&refused), "{refused:?}");
    assert_eq!(site.stored_digest(id).await, asked, "no new plan");
    // The asker may not make the call any more: found out by somebody who could.
    grants(ctx, "keeper", &["admin.access"]).await;
    let refused = approvals::approve(ctx, &dan, id, "anything").await;
    assert!(refused.is_err() && !conflict(&refused), "{refused:?}");
    assert_eq!(site.state(id).await, State::Waiting);
    assert!(site.approve(&operator(), id).await.is_err());
    assert_eq!(site.state(id).await, State::Ended);
}

/// BR10: the record of an approved deletion names the request, as that of any other call.
#[corlith_db::test]
async fn an_approved_deletion_is_recorded_with_its_request(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let note = site.note("Old").await;
    let id = site.asks(&note).await;
    let ada = session(ctx, &site.ada, true).await;
    site.approve(&ada, id).await.expect("approved");
    let deleted = site.records("content.delete").await;
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].summary["approval"], json!(id), "{deleted:?}");
    assert_eq!(deleted[0].actor_name, "ada");
}

/// BR10: what an approved call saves moves no publish schedule of the approver, whose own save it
/// is: here a new key for an item of theirs that waits to be published.
#[corlith_db::test]
async fn an_approved_save_moves_no_schedule(db: Db) {
    use corlith_kernel::editorial::schedule;
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let token = wide(ctx, &[&NOTES[..], &["content.set_keys"]].concat()).await;
    let root = ctx.users.find_by_username("root").await;
    let root = root.expect("read").expect("root");
    let root = session(ctx, &root, true).await;
    let note = site.note("Waiting").await;
    schedule::set(
        ctx,
        root.principal(),
        root.actor(),
        &ident("content"),
        note.id,
        schedule::Action::Publish,
        Some(chrono::Utc::now() + chrono::TimeDelta::hours(1)),
        Some(note.revision_id),
    )
    .await
    .expect("scheduled");
    let input = json!({ "type": "note", "id": note.id, "key": "a_key" });
    let id = site.asks_with(&token, "content.rekey", input).await;
    site.approve(&root, id).await.expect("approved");
    let now = ctx.entities.get_raw(note.id).await.expect("item");
    assert_ne!(now.revision_id, note.revision_id, "it was saved");
    let saved = ctx.entities.get_revision(now.revision_id).await;
    assert_eq!(
        saved.expect("revision").author_id,
        root.principal().user_id(),
        "as theirs"
    );
    let pending = schedule::pending_for(ctx, note.id).await.expect("read");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].base_revision, Some(note.revision_id));
}

/// BR11: what is more than a person looks through is refused by its number, before anything asks
/// for each of the things whether the asker may delete it.
#[corlith_db::test]
async fn too_much_is_refused_before_it_is_looked_at(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    referrers(ctx, "part", "content", "cascade").await;
    let note = site.note("Old").await;
    for at in 0..approvals::MAX_TOUCHED {
        referrer(ctx, "part", &format!("Part {at}"), note.id).await;
    }
    let refused = site.call("approval.ask", &deletion(&note)).await;
    assert_eq!(refused.status.as_u16(), 422, "{}", refused.text());
}

/// Exploit (BS14): beyond the bound nobody is asked whether they may delete each thing that goes, so
/// somebody who may not delete them all read the input and the reason.
#[corlith_db::test]
async fn a_request_that_grew_beyond_the_bound_is_read_by_administrators_alone(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    referrers(ctx, "part", "content", "cascade").await;
    let note = site.note("Old").await;
    let id = site.asks(&note).await;
    // `ada` may delete the note, and none of its parts.
    let ada = session(ctx, &site.ada, true).await;
    let shown = approvals::show(ctx, &ada, id).await.expect("shown");
    assert!(shown.readable, "nothing but the note goes");
    referrer(ctx, "part", "Part", note.id).await;
    let shown = approvals::show(ctx, &ada, id).await.expect("shown");
    assert!(!shown.readable, "she may not delete the part");
    for at in 0..approvals::MAX_TOUCHED {
        referrer(ctx, "part", &format!("Part {at}"), note.id).await;
    }
    let shown = approvals::show(ctx, &ada, id).await.expect("shown");
    assert!(!shown.readable, "{shown:?}");
    assert_eq!(shown.request.input, Value::Null);
    assert_eq!(shown.request.reason, "");
    assert_eq!((shown.site, shown.site_refuses), (None, None));
    let shown = approvals::show(ctx, &operator(), id).await.expect("shown");
    assert!(shown.readable && shown.request.input != Value::Null);
    assert!(shown.site_refuses.is_some(), "why it cannot be approved");
}

/// An item with review stages is taken down by a move, which is asked for as any takedown is. The
/// approver reads the move and its note, and the item leaves the published stage by it.
#[corlith_db::test]
async fn a_takedown_by_a_stage_move_is_asked_for(db: Db) {
    let mut site = Site::new(db).await;
    let ctx = &site.ctx().clone();
    let note = site.note("Old").await;
    publish(ctx, &note).await;
    let set = json!({
        "name": "desk", "label": "Desk", "start": "draft", "subtypes": ["note"],
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "published", "label": "Published", "live": true }
        ],
        "moves": [
            { "name": "publish", "label": "Publish", "from": ["draft"], "to": "published" },
            { "name": "withdraw", "label": "Withdraw", "from": ["published"], "to": "draft" }
        ]
    });
    let set = serde_json::from_value(set).expect("a stage set");
    corlith_kernel::stages::config::save(ctx, &Actor::testing_operator(), set, true)
        .await
        .expect("saved");
    let ask = json!({ "tool": "content.unpublish", "input": {
        "type": "note", "id": note.id, "move": "withdraw", "note": "Out of date",
    } });
    // Not without the move's own permission.
    let refused = site.call("approval.ask", &ask).await;
    assert_eq!(refused.status.as_u16(), 403, "{}", refused.text());
    ctx.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "keeper",
            "stage_move.desk.withdraw",
        )
        .await
        .expect("granted");
    let scope = [&NOTES[..], &["stage_move.desk.withdraw"]].concat();
    site.token = token(ctx, &site.helper, &scope).await;
    let asked = site.call("approval.ask", &ask).await;
    assert_eq!(asked.status.as_u16(), 200, "{}", asked.text());
    let id = Uuid::try_parse(find(&asked.json(), "request").as_str().expect("id")).expect("uuid");
    let told = site.told(&operator(), id).await.lines().join("\n");
    assert!(
        told.contains("withdraw") && told.contains("Out of date"),
        "{told}"
    );
    // A newer version begun meanwhile is told, for the takedown leaves it where it is.
    let stays = "its newer version in review stays there";
    assert!(!told.contains(stays), "{told}");
    let edit = EntityEdit {
        title: "Newer".to_owned(),
        published: true,
        fields: note.fields.clone(),
    };
    let by = operator();
    let current = ctx.entities.get_raw(note.id).await.expect("note");
    ctx.entity_access
        .update(by.principal(), note.id, current.revision_id, edit)
        .await
        .expect("a next version");
    let told = site.told(&operator(), id).await.lines().join("\n");
    assert!(told.contains(stays), "{told}");
    site.approve(&operator(), id).await.expect("approved");
    let now = ctx.entities.get_raw(note.id).await.expect("note");
    assert_eq!((now.status, now.stage.as_deref()), (false, Some("draft")));
    assert!(now.pending.is_some(), "it stays");
    let moves = site.records("content.stage.move").await;
    assert_eq!(moves[0].summary["approval"], json!(id), "{moves:?}");
}
