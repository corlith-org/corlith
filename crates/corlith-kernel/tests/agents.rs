//! Agents as principals (ARCHITECTURE "Agents as principals"), on every backend, as whoever
//! holds an agent's token meets them: never more than its owner now nor than its scope, gone
//! with its owner, no way to a person's rights, credentials, authority or anything destructive;
//! named with its owner in the audit log and in the record of content; held to its budgets
//! whatever the server; and stopped by a pause at the next request.

use axum::body::Body;
use axum::http::{Method, Request};
use corlith_auth::{NewRole, NewUser, User, UserStatus};
use corlith_core::{Error, Identifier};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::{FieldDefinition, Subtype};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::editorial::{PUBLISHING_SCHEDULE, schedule};
use corlith_kernel::governance::agents::{
    self, AGENTS_ADMINISTER, Agent, Budgets, NewAgent, NewAgentToken,
};
use corlith_kernel::governance::api_tokens::{self, NewToken};
use corlith_kernel::governance::{self, Actor, AuditQuery, Bearer, Origin, two_step};
use corlith_kernel::language::{self, Direction, Language, LanguageSettings};
use corlith_kernel::paths;
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";
const SCOPE: [&str; 5] = [
    "admin.access",
    "content.view_published",
    "content.view_unpublished",
    "content.note.create",
    "content.note.edit_any",
];

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

async fn app(db: Db) -> App {
    AppBuilder::testing(db)
        .settings(|settings| settings.api.enabled = true)
        .build()
        .await
        .expect("builds")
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
    ctx.roles
        .set_permissions(&authorized, role, permissions.iter().copied())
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

/// The `note` content type, the role `writer` (notes, agents) and its account `ada`.
async fn ada(ctx: &AppContext) -> User {
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("note"), "Note").with_field(FieldDefinition::new(
                name("body"),
                "Body",
                name("text"),
            )),
        )
        .await
        .expect("subtype");
    role(
        ctx,
        "writer",
        &[&SCOPE[..], &["api.tokens.own", AGENTS_ADMINISTER]].concat(),
    )
    .await;
    user(ctx, "ada", &["writer"]).await
}

async fn agent(ctx: &AppContext, owner: &User, budgets: Budgets) -> Agent {
    agents::create(
        ctx,
        &Actor::testing_operator(),
        NewAgent {
            name: format!("{}-helper", owner.username),
            owner: owner.id,
            budgets,
        },
    )
    .await
    .expect("agent")
}

fn scoped(scopes: &[&str]) -> NewAgentToken {
    NewAgentToken {
        name: "worker".to_owned(),
        scopes: scopes.iter().map(|scope| (*scope).to_owned()).collect(),
        expires_in_days: None,
    }
}

async fn token(ctx: &AppContext, agent: &Agent, scopes: &[&str]) -> String {
    agents::create_token(ctx, &Actor::testing_operator(), agent.id, scoped(scopes))
        .await
        .expect("token")
        .token
        .expose()
        .to_owned()
}

async fn call(app: &App, method: Method, path: &str, token: &str, body: &Value) -> TestResponse {
    let request = Request::builder()
        .method(method)
        .uri(format!("/api/v1{path}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(match body {
            Value::Null => Body::empty(),
            body => Body::from(body.to_string()),
        })
        .expect("request");
    TestClient::new(app.router())
        .send_without_xsrf(request)
        .await
}

/// [`call`], changing what is at `revision` now.
async fn change(
    app: &App,
    method: Method,
    path: &str,
    token: &str,
    revision: Uuid,
    body: &Value,
) -> TestResponse {
    let request = Request::builder()
        .method(method)
        .uri(format!("/api/v1{path}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .header("if-match", format!("\"{}\"", revision.simple()))
        .body(Body::from(body.to_string()))
        .expect("request");
    TestClient::new(app.router())
        .send_without_xsrf(request)
        .await
}

async fn me(app: &App, token: &str) -> TestResponse {
    call(app, Method::GET, "/me", token, &Value::Null).await
}

async fn write(app: &App, token: &str, title: &str) -> TestResponse {
    let note = json!({ "title": title, "fields": { "body": "b" } });
    call(app, Method::POST, "/types/note/items", token, &note).await
}

fn status(response: &TestResponse) -> u16 {
    response.status.as_u16()
}

async fn records(ctx: &AppContext, action: &str) -> Vec<governance::AuditEntry> {
    let query = AuditQuery {
        action: Some(action.to_owned()),
        limit: 50,
        ..AuditQuery::default()
    };
    governance::audit_log(ctx, &query)
        .await
        .expect("log")
        .entries
}

fn denied<T>(result: Result<T, Error>) -> bool {
    matches!(result, Err(Error::AccessDenied(_)))
}

/// An agent is its owner's authority within its scope, and whatever its owner loses it loses in
/// the same moment; it is told its own name and not its owner's address.
#[corlith_db::test]
async fn an_agent_never_has_more_than_its_owner_now_nor_than_its_scope(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = ada(ctx).await;
    let helper = agent(ctx, &ada, Budgets::default()).await;
    let writes = token(ctx, &helper, &SCOPE).await;
    let reads = token(ctx, &helper, &["content.view_published"]).await;

    let known = me(&app, &writes).await;
    assert_eq!(status(&known), 200, "{}", known.text());
    let known = known.json();
    assert_eq!(known["agent"]["name"], "ada-helper", "{known}");
    assert_eq!(known["email"], Value::Null, "{known}");
    let path = format!("/users/{}", ada.id);
    let owner = call(&app, Method::GET, &path, &writes, &Value::Null).await;
    assert!(!owner.text().contains("ada@"), "{}", owner.text());
    assert_eq!(status(&write(&app, &writes, "One").await), 201);
    assert_eq!(
        status(&write(&app, &reads, "Two").await),
        403,
        "past its scope"
    );
    // No token reaches past the owner.
    let wide = agents::create_token(
        ctx,
        &Actor::testing_operator(),
        helper.id,
        scoped(&["user.administer"]),
    )
    .await;
    assert!(matches!(wide, Err(Error::Validation(_))), "{wide:?}");
    // One with no scope at all would be the owner's whole authority.
    let none = agents::create_token(ctx, &Actor::testing_operator(), helper.id, scoped(&[])).await;
    assert!(none.is_err(), "{none:?}");

    // The owner loses a permission: the agent with it, its token untouched.
    let kept = SCOPE
        .into_iter()
        .filter(|scope| *scope != "content.note.create");
    ctx.roles
        .set_permissions(&corlith_auth::testing::authorized(), "writer", kept)
        .await
        .expect("narrowed");
    assert_eq!(status(&write(&app, &writes, "Three").await), 403);
    assert_eq!(status(&me(&app, &writes).await), 200);

    // The owner is blocked: the agent is nobody. Unblocked, then deleted: gone for good.
    let operator = Actor::testing_operator();
    governance::set_user_status(ctx, &operator, ada.id, UserStatus::Blocked)
        .await
        .expect("blocked");
    assert_eq!(status(&me(&app, &writes).await), 401);
    let bob = user(ctx, "bob", &["writer"]).await;
    let other = agent(ctx, &bob, Budgets::default()).await;
    let others = token(ctx, &other, &["content.view_published"]).await;
    assert_eq!(status(&me(&app, &others).await), 200);
    governance::delete_user(ctx, &operator, bob.id)
        .await
        .expect("deleted");
    assert_eq!(status(&me(&app, &others).await), 401);
    let gone = agents::find(ctx, other.id).await.expect("read");
    let gone = gone.expect("kept for the record");
    assert_eq!(gone.state(), "deleted");
    assert!(gone.deleted_at.is_some(), "ended with its owner");
}

/// Exploit: whoever holds an agent's token asks for what would outlive or widen it. Through the
/// API nothing of the kind opens, whatever its owner and its scope hold; and at the gate itself an
/// actor that names an agent is refused even as a stepped-up administrator's.
#[corlith_db::test]
async fn an_agent_mints_nothing_changes_no_authority_and_has_no_persons_rights(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = user(ctx, "root", &["administrator"]).await;
    let helper = agent(ctx, &root, Budgets::default()).await;
    let held = token(
        ctx,
        &helper,
        &[
            "admin.access",
            AGENTS_ADMINISTER,
            "api.tokens.own",
            "api.tokens.administer",
            "user.administer",
        ],
    )
    .await;
    let agents_before = agents::list(ctx).await.expect("list").len();
    for (tool, input) in [
        ("agent.pause", json!({ "agent": "root-helper" })),
        (
            "agent.pause?dry_run=true",
            json!({ "agent": "root-helper" }),
        ),
        (
            "agent.create",
            json!({ "agent": "second", "owner": "root" }),
        ),
        ("agent.resume", json!({ "agent": "root-helper" })),
        (
            "agent.set_budgets",
            json!({ "agent": "root-helper", "calls_per_minute": 6000 }),
        ),
        (
            "agent.create_token",
            json!({ "agent": "root-helper", "name": "n", "scopes": ["admin.access"] }),
        ),
        ("agent.delete", json!({ "agent": "root-helper" })),
        ("agent.pause_all", json!({})),
        ("user.block", json!({ "username": "root" })),
        ("user.delete", json!({ "username": "root" })),
    ] {
        let answer = call(&app, Method::POST, &format!("/tools/{tool}"), &held, &input).await;
        assert_eq!(status(&answer), 403, "{tool}: {}", answer.text());
    }
    let mint = json!({ "name": "mine", "scopes": ["admin.access"] });
    let minted = call(&app, Method::POST, "/tokens", &held, &mint).await;
    assert!(status(&minted) >= 400, "{}", minted.text());
    assert_eq!(agents::list(ctx).await.expect("list").len(), agents_before);
    let (tokens, _) = api_tokens::list(ctx, None, 0, 10).await.expect("tokens");
    assert_eq!(tokens.len(), 1, "no credential was made");

    // The gate, should a front ever let one through: stepped up, unnarrowed, an administrator's.
    let forged = |origin: Origin| Actor::user(root.id).from_origin(origin);
    let as_agent = || Origin::testing(Bearer::Token, true).testing_agent(helper.id);
    let person = forged(Origin::testing(Bearer::Token, true));
    let machine = forged(as_agent());
    assert!(person.is_unnarrowed_self(root.id));
    assert!(!machine.is_unnarrowed_self(root.id), "never its owner");
    let new = |name: &str| NewAgent {
        name: name.to_owned(),
        owner: root.id,
        budgets: Budgets::default(),
    };
    let own = || NewToken {
        owner: root.id,
        name: "n".to_owned(),
        scopes: Some(vec!["admin.access".to_owned()]),
        expires_in_days: None,
    };
    let limits = Budgets::MAX;
    assert!(denied(agents::create(ctx, &machine, new("third")).await));
    assert!(denied(
        agents::create_token(ctx, &machine, helper.id, scoped(&["admin.access"])).await
    ));
    assert!(denied(api_tokens::create(ctx, &machine, own()).await));
    assert!(denied(
        agents::set_budgets(ctx, &machine, helper.id, limits).await
    ));
    assert!(denied(agents::pause(ctx, &machine, helper.id).await));
    assert!(denied(agents::pause_all(ctx, &machine).await));
    assert!(denied(agents::resume(ctx, &machine, helper.id).await));
    assert!(denied(agents::resume_all(ctx, &machine).await));
    assert!(denied(agents::delete(ctx, &machine, helper.id).await));
    assert!(denied(two_step::cancel(ctx, &machine).await));
    // The same person, no agent named: each refusal above was the agent's.
    agents::create(ctx, &person, new("third"))
        .await
        .expect("a person makes one");
    api_tokens::create(ctx, &person, own())
        .await
        .expect("a person mints one");
    // And with no step-up a person's session widens nothing either.
    let session = forged(Origin::testing(Bearer::Session, false));
    for refused in [
        agents::create(ctx, &session, new("fourth")).await.map(drop),
        agents::set_budgets(ctx, &session, helper.id, limits)
            .await
            .map(drop),
        agents::create_token(ctx, &session, helper.id, scoped(&["admin.access"]))
            .await
            .map(drop),
        agents::resume(ctx, &session, helper.id).await.map(drop),
        agents::resume_all(ctx, &session).await,
        agents::delete(ctx, &session, helper.id).await.map(drop),
    ] {
        assert!(refused.is_err(), "no step-up");
    }
}

/// Who may do what to whose agent: its owner and administrators; a holder of the permission may
/// stop another's agent, and do nothing for it.
#[corlith_db::test]
async fn an_agent_is_its_owners_or_an_administrators_to_widen(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = ada(ctx).await;
    let eve = user(ctx, "eve", &["writer"]).await;
    let nobody = user(ctx, "nobody", &[]).await;
    let helper = agent(ctx, &ada, Budgets::default()).await;
    let as_eve = Actor::unattended(eve.id);
    let new = |owner: Uuid, name: &str| NewAgent {
        name: name.to_owned(),
        owner,
        budgets: Budgets::default(),
    };
    // An agent for somebody else would act with that account's authority.
    assert!(denied(
        agents::create(ctx, &as_eve, new(ada.id, "eves")).await
    ));
    assert!(denied(
        agents::create_token(ctx, &as_eve, helper.id, scoped(&["admin.access"])).await
    ));
    assert!(denied(
        agents::set_budgets(ctx, &as_eve, helper.id, Budgets::MAX).await
    ));
    let bystander = Actor::unattended(nobody.id);
    assert!(denied(
        agents::create(ctx, &bystander, new(nobody.id, "own")).await
    ));
    assert!(denied(agents::pause(ctx, &bystander, helper.id).await));
    assert!(denied(agents::pause_all(ctx, &bystander).await));
    assert!(denied(agents::delete(ctx, &bystander, helper.id).await));
    agents::create(ctx, &as_eve, new(eve.id, "eves"))
        .await
        .expect("one of her own");
    // A name is one agent's for ever, and none looks like another.
    let operator = Actor::testing_operator();
    agents::delete(ctx, &operator, helper.id)
        .await
        .expect("deleted");
    for name in ["ada-helper", "Ada", "a b", "", "-a", "ada\u{200b}"] {
        let made = agents::create(ctx, &operator, new(ada.id, name)).await;
        assert!(matches!(made, Err(Error::Validation(_))), "{name:?}");
    }
}

/// The audit log and the record of a content save name the agent and its owner.
#[corlith_db::test]
async fn what_an_agent_did_names_it_and_its_owner(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = ada(ctx).await;
    let helper = agent(ctx, &ada, Budgets::default()).await;
    let held = token(ctx, &helper, &SCOPE).await;
    let made = write(&app, &held, "One").await;
    assert_eq!(status(&made), 201, "{}", made.text());
    let id = Uuid::try_parse(made.json()["item"]["id"].as_str().expect("id")).expect("uuid");
    let revisions = ctx.entities.revisions(id).await.expect("revisions");
    let by = revisions[0].attribution.as_ref().expect("recorded");
    assert_eq!(by.kind, "agent");
    assert_eq!(by.agent, Some(helper.id));
    assert_eq!(revisions[0].author_id, Some(ada.id), "its owner answers");
    assert!(by.token.is_some());

    // Giving up its own token is recorded whatever the scope.
    let gave_up = call(&app, Method::DELETE, "/tokens/current", &held, &Value::Null).await;
    assert!(status(&gave_up) < 300, "{}", gave_up.text());
    let record = &records(ctx, "api.token.revoke").await[0];
    assert_eq!(record.actor_kind, "agent");
    assert_eq!(record.actor_id, Some(helper.id.to_string()));
    assert_eq!(record.actor_name, "ada-helper (agent of ada)");
    assert_eq!(status(&me(&app, &held).await), 401);
}

/// A budget holds across servers, says when to come back, and running out is recorded once a day.
#[corlith_db::test]
async fn budgets_refuse_with_when_to_come_back_and_are_recorded_once(db: Db) {
    // Two servers of one site.
    let first = app(db.clone()).await;
    let second = app(db).await;
    let ctx = first.context();
    let ada = ada(ctx).await;
    let few = Budgets {
        changes_per_day: 2,
        ..Budgets::default()
    };
    let helper = agent(ctx, &ada, few).await;
    let held = token(ctx, &helper, &SCOPE).await;
    assert_eq!(status(&write(&first, &held, "One").await), 201);
    assert_eq!(status(&write(&second, &held, "Two").await), 201);
    for server in [&first, &second, &first] {
        let refused = write(server, &held, "Three").await;
        assert_eq!(status(&refused), 429, "{}", refused.text());
        assert_eq!(refused.json()["error"]["code"], "rate_limited");
        let wait: u64 = refused
            .headers
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse().ok())
            .expect("when to come back");
        assert!((1..=86_400).contains(&wait), "{wait}");
        assert_eq!(status(&me(server, &held).await), 200, "reading goes on");
    }
    let told = records(ctx, "agent.budget.exhausted").await;
    assert_eq!(told.len(), 1, "once, and not per call");
    assert_eq!(told[0].target, "ada-helper");
    assert_eq!(told[0].summary["budget"], "changes");

    let none = Budgets {
        calls_per_minute: 0,
        ..few
    };
    agents::set_budgets(ctx, &Actor::testing_operator(), helper.id, none)
        .await
        .expect("no calls");
    assert_eq!(
        status(&me(&second, &held).await),
        429,
        "from the next request"
    );
}

/// A pause of one agent or of all holds from the next request on every server; its owner cannot
/// end somebody else's, by no detour (exploit: pausing it again to make the pause one's own).
#[corlith_db::test]
async fn a_pause_holds_at_once_everywhere_and_is_not_its_owners_to_end(db: Db) {
    let first = app(db.clone()).await;
    let second = app(db).await;
    let ctx = first.context();
    let ada = ada(ctx).await;
    let root = user(ctx, "root", &["administrator"]).await;
    let helper = agent(ctx, &ada, Budgets::default()).await;
    let held = token(ctx, &helper, &SCOPE).await;
    let owner = Actor::unattended(ada.id);
    let admin = Actor::unattended(root.id);
    assert_eq!(status(&me(&second, &held).await), 200);

    // The owner's own pause is the owner's to end.
    agents::pause(ctx, &owner, helper.id).await.expect("paused");
    assert_eq!(status(&me(&second, &held).await), 403);
    agents::resume(ctx, &owner, helper.id)
        .await
        .expect("resumed");
    assert_eq!(status(&me(&second, &held).await), 200);

    // An administrator's is not, also when it came after the owner's.
    agents::pause(ctx, &owner, helper.id).await.expect("paused");
    agents::pause(ctx, &admin, helper.id).await.expect("paused");
    agents::pause(ctx, &owner, helper.id).await.expect("again");
    assert!(denied(agents::resume(ctx, &owner, helper.id).await));
    assert_eq!(status(&me(&second, &held).await), 403);
    agents::resume(ctx, &admin, helper.id)
        .await
        .expect("resumed");

    // All at once: this server and the other; the owner's own account is not touched.
    agents::pause_all(ctx, &owner).await.expect("all paused");
    assert_eq!(status(&me(&first, &held).await), 403);
    let refused = me(&second, &held).await;
    assert_eq!(status(&refused), 403);
    let own = api_tokens::create(
        ctx,
        &Actor::testing_operator(),
        NewToken {
            owner: ada.id,
            name: "ada".to_owned(),
            scopes: None,
            expires_in_days: None,
        },
    )
    .await
    .expect("token");
    assert_eq!(status(&me(&second, own.token.expose()).await), 200);
    assert!(denied(agents::resume_all(ctx, &owner).await));
    agents::resume_all(ctx, &admin).await.expect("resumed");
    assert_eq!(status(&me(&second, &held).await), 200);
}

/// A tool that changes something is a change like any other, through both web fronts, and its dry
/// run is none; the agent interface says in its answer when to come back.
#[corlith_db::test]
async fn a_tools_change_counts_and_its_dry_run_does_not(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = ada(ctx).await;
    let one = Budgets {
        changes_per_day: 1,
        ..Budgets::default()
    };
    let helper = agent(ctx, &ada, one).await;
    let held = token(ctx, &helper, &SCOPE).await;
    let note = json!({ "type": "note", "title": "By a tool", "values": { "body": "b" } });
    let create = |path: &'static str| {
        let (app, held, note) = (&app, &held, &note);
        async move { call(app, Method::POST, path, held, note).await }
    };
    for _ in 0..2 {
        let dry = create("/tools/content.create?dry_run=true").await;
        assert_eq!(status(&dry), 200, "{}", dry.text());
    }
    let made = create("/tools/content.create").await;
    assert_eq!(status(&made), 200, "{}", made.text());
    let refused = create("/tools/content.create").await;
    assert_eq!(status(&refused), 429, "{}", refused.text());
    let asked = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "content.create", "arguments": note },
    });
    let refused = call(&app, Method::POST, "/agent", &held, &asked).await;
    assert!(refused.text().contains("retry_after"), "{}", refused.text());
}

/// Exploit: rows changed past the gate, or restored from a backup, while a token of the agent goes
/// on. A token whose agent is deleted, is somebody else's or whose scope is gone stands for
/// nobody, and an agent whose counters are missing has nothing to spend.
#[corlith_db::test]
async fn a_token_whose_agent_does_not_stand_is_nobodys(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    let ada = ada(ctx).await;
    let eve = user(ctx, "eve", &["writer"]).await;
    let helper = agent(ctx, &ada, Budgets::default()).await;
    let held = token(ctx, &helper, &SCOPE).await;
    let set = |column: &'static str, value: Expr| {
        let (db, id) = (db.clone(), helper.id);
        async move {
            let update = Query::update()
                .table("agents")
                .value(column, value)
                .and_where(Expr::col("id").eq(id))
                .to_owned();
            db.execute(&update).await.expect("changed");
        }
    };
    let now = corlith_db::Timestamp::now();
    set("deleted_at", Expr::val(now)).await;
    assert_eq!(status(&me(&app, &held).await), 401, "deleted");
    set(
        "deleted_at",
        Expr::val(Option::<corlith_db::Timestamp>::None),
    )
    .await;
    assert_eq!(status(&me(&app, &held).await), 200);
    set("owner_id", Expr::val(eve.id)).await;
    assert_eq!(status(&me(&app, &held).await), 401, "another's");
    set("owner_id", Expr::val(ada.id)).await;
    set("state", Expr::val("something later")).await;
    assert_eq!(status(&me(&app, &held).await), 403, "a state not known");
    set("state", Expr::val("active")).await;
    assert_eq!(status(&me(&app, &held).await), 200);

    let gone = Query::delete()
        .from_table("agent_use")
        .and_where(Expr::col("agent_id").eq(helper.id))
        .to_owned();
    db.execute(&gone).await.expect("deleted");
    assert_eq!(status(&me(&app, &held).await), 429, "no counters");
    let again = token(ctx, &helper, &SCOPE).await;
    assert_eq!(status(&me(&app, &again).await), 200, "made anew");

    let unscoped = Query::update()
        .table("api_tokens")
        .value("scopes", Option::<String>::None)
        .and_where(Expr::col("agent_id").eq(helper.id))
        .to_owned();
    db.execute(&unscoped).await.expect("changed");
    assert_eq!(status(&me(&app, &held).await), 401, "no scope");
}

/// Call tool `name` through the web API with `token`.
async fn tool(app: &App, token: &str, name: &str, input: &Value) -> TestResponse {
    call(app, Method::POST, &format!("/tools/{name}"), token, input).await
}

/// A token of `owner`'s own, with this scope.
async fn own_token(ctx: &AppContext, owner: &User, scopes: &[&str]) -> String {
    let new = NewToken {
        owner: owner.id,
        name: "own".to_owned(),
        scopes: Some(scopes.iter().map(|scope| (*scope).to_owned()).collect()),
        expires_in_days: None,
    };
    let made = api_tokens::create(ctx, &Actor::testing_operator(), new).await;
    made.expect("token").token.expose().to_owned()
}

/// Exploit (seventy-second review BM4): the tools showed an agent every address, its owner's
/// included, that `/users` hid from it, and a search told them to anybody piece by piece. The
/// tools and the web API answer alike: all with `user.administer`, a person their own, an agent
/// none.
#[corlith_db::test]
async fn bm4_the_tools_show_no_address_the_web_api_hides(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let sees = ["admin.access", "user.view"];
    let administers = ["admin.access", "user.view", "user.administer"];
    role(ctx, "keeper", &administers).await;
    let kim = user(ctx, "kim", &["keeper"]).await;
    user(ctx, "bob", &[]).await;
    let helper = agent(ctx, &kim, Budgets::default()).await;
    for (held, own, all) in [
        (token(ctx, &helper, &sees).await, false, false),
        (token(ctx, &helper, &administers).await, true, true),
        (own_token(ctx, &kim, &sees).await, true, false),
        (own_token(ctx, &kim, &administers).await, true, true),
    ] {
        let users = call(&app, Method::GET, "/users", &held, &Value::Null).await;
        assert_eq!(status(&users), 200, "{}", users.text());
        let listed = tool(&app, &held, "user.list", &json!({})).await;
        assert_eq!(status(&listed), 200, "{}", listed.text());
        for (name, seen) in [("kim", own), ("bob", all)] {
            let shown = tool(&app, &held, "user.show", &json!({ "username": name })).await;
            let rows = |of: &Value| {
                let row = of.as_array().expect("rows").iter();
                let row = row.clone().find(|row| row["username"] == name);
                row.expect("the account")["email"].clone()
            };
            let expected = if seen {
                json!(format!("{name}@example.com"))
            } else {
                Value::Null
            };
            assert_eq!(rows(&users.json()["items"]), expected, "{name}");
            assert_eq!(rows(&listed.json()["users"]), expected, "{name}");
            assert_eq!(shown.json()["email"], expected, "{name}");
        }
        let searched = tool(&app, &held, "user.list", &json!({ "search": "bob@" })).await;
        let asked = call(&app, Method::GET, "/users?q=bob@", &held, &Value::Null).await;
        let expected = if all { 200 } else { 403 };
        assert_eq!(status(&searched), expected, "{}", searched.text());
        assert_eq!(status(&asked), expected, "{}", asked.text());
    }
}

/// Seventy-second review BM5: stopping an agent only takes away, so whoever holds the permission
/// does it at once, with a session that has not stepped up or a token whose scope names it, on
/// both fronts; ending a pause stays with an account that has shown it is itself.
#[corlith_db::test]
async fn bm5_a_persons_token_pauses_and_does_not_resume(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = ada(ctx).await;
    let eve = user(ctx, "eve", &["writer"]).await;
    let helper = agent(ctx, &ada, Budgets::default()).await;
    let held = token(ctx, &helper, &SCOPE).await;
    let own = own_token(ctx, &eve, &["admin.access", AGENTS_ADMINISTER]).await;
    let narrow = own_token(ctx, &eve, &["admin.access"]).await;
    let one = json!({ "agent": "ada-helper" });
    let refused = tool(&app, &narrow, "agent.pause", &one).await;
    assert_eq!(status(&refused), 403, "not in its scope");
    assert_eq!(status(&me(&app, &held).await), 200);

    let paused = tool(&app, &own, "agent.pause", &one).await;
    assert_eq!(status(&paused), 200, "{}", paused.text());
    assert_eq!(paused.json()["state"], "paused");
    assert_eq!(status(&me(&app, &held).await), 403);
    let resumed = tool(&app, &own, "agent.resume", &one).await;
    assert_eq!(status(&resumed), 403, "{}", resumed.text());
    let operator = Actor::testing_operator();
    agents::resume(ctx, &operator, helper.id).await.expect("on");

    // Every agent, through the agent interface with a person's token.
    let asked = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "agent.pause_all", "arguments": {} },
    });
    let all = call(&app, Method::POST, "/agent", &own, &asked).await;
    assert_eq!(all.json()["result"]["isError"], false, "{}", all.text());
    assert!(agents::all_paused(ctx).await.expect("read"));
    assert_eq!(status(&me(&app, &held).await), 403);
    let resumed = tool(&app, &own, "agent.resume_all", &json!({})).await;
    assert_eq!(status(&resumed), 403, "{}", resumed.text());
    assert!(agents::all_paused(ctx).await.expect("read"));
    agents::resume_all(ctx, &operator).await.expect("on");

    let session = Actor::user(eve.id).from_origin(Origin::testing(Bearer::Session, false));
    agents::pause(ctx, &session, helper.id).await.expect("one");
    agents::pause_all(ctx, &session).await.expect("all");
}

/// Exploit (seventy-second review BM6): an agent with `agents.administer` in its scope read who
/// the others are, whose, with which budgets and tokens. It reads about itself alone, and is told
/// the same of another agent as of a name nobody has.
#[corlith_db::test]
async fn bm6_an_agent_reads_about_itself_alone(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = ada(ctx).await;
    let eve = user(ctx, "eve", &["writer"]).await;
    let helper = agent(ctx, &ada, Budgets::default()).await;
    agent(ctx, &eve, Budgets::default()).await;
    let held = token(ctx, &helper, &["admin.access", AGENTS_ADMINISTER]).await;
    let itself = tool(&app, &held, "agent.show", &json!({ "agent": "ada-helper" })).await;
    assert_eq!(status(&itself), 200, "{}", itself.text());
    assert_eq!(itself.json()["owner"], "ada");
    let refused = |name: &'static str, input: Value| {
        let (app, held) = (&app, &held);
        async move {
            let answer = tool(app, held, name, &input).await;
            assert_eq!(status(&answer), 403, "{name}: {}", answer.text());
            answer.json()["error"].clone()
        }
    };
    let another = refused("agent.show", json!({ "agent": "eve-helper" })).await;
    let nobody = refused("agent.show", json!({ "agent": "no-such-agent" })).await;
    assert_eq!(another, nobody);
    refused("agent.list", json!({})).await;
    refused("agent.policy", json!({})).await;
    // A person with the same scope reads about all of them.
    let own = own_token(ctx, &ada, &["admin.access", AGENTS_ADMINISTER]).await;
    for (name, input) in [
        ("agent.show", json!({ "agent": "eve-helper" })),
        ("agent.list", json!({})),
        ("agent.policy", json!({})),
    ] {
        assert_eq!(status(&tool(&app, &own, name, &input).await), 200, "{name}");
    }
}

/// Exploit (seventy-fourth review BO2): what imports did names unpublished items by their titles,
/// and was kept from the agent interface instead of from agents: an agent's token read it through
/// the web API's tools, and a person's token was refused on the agent interface.
#[corlith_db::test]
async fn bo2_no_agent_reads_what_imports_did_and_a_person_does_on_every_front(db: Db) {
    const IMPORTS: &str = corlith_kernel::imports::IMPORT_ADMINISTER;
    let app = app(db).await;
    let ctx = app.context();
    let ada = ada(ctx).await;
    role(ctx, "mover", &[IMPORTS]).await;
    ctx.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            ada.id,
            ["writer", "mover"],
        )
        .await
        .expect("roles");
    let helper = agent(ctx, &ada, Budgets::default()).await;
    let held = token(ctx, &helper, &["admin.access", IMPORTS]).await;
    let own = own_token(ctx, &ada, &["admin.access", IMPORTS]).await;
    // Without a run, and with one named (seventy-sixth review BQ7): a person is told that there is
    // none, an agent is not even told that.
    let named = json!({ "run": uuid::Uuid::now_v7() });
    for name in ["import.status", "import.messages"] {
        let answer = tool(&app, &held, name, &named).await;
        assert_eq!(status(&answer), 403, "{name}: {}", answer.text());
        let answer = tool(&app, &own, name, &named).await;
        assert_eq!(status(&answer), 404, "{name}: {}", answer.text());
        let through_agents = async |token: &str| {
            let request = json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": name, "arguments": {} },
            });
            let answer = call(&app, Method::POST, "/agent", token, &request).await;
            assert_eq!(status(&answer), 200, "{name}: {}", answer.text());
            answer.json()["result"].clone()
        };
        let answer = tool(&app, &held, name, &json!({})).await;
        assert_eq!(status(&answer), 403, "{name}: {}", answer.text());
        assert_eq!(through_agents(&held).await["isError"], true, "{name}");
        let request = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": name, "arguments": named },
        });
        let told = async |token: &str| {
            let answer = call(&app, Method::POST, "/agent", token, &request).await;
            let result = answer.json()["result"].clone();
            assert_eq!(result["isError"], true, "{name}: {result}");
            result.to_string()
        };
        let (agents, persons) = (told(&held).await, told(&own).await);
        assert!(
            agents.contains("an agent does not read"),
            "{name}: {agents}"
        );
        assert!(
            !persons.contains("an agent does not read"),
            "{name}: {persons}"
        );
        let answer = tool(&app, &own, name, &json!({})).await;
        assert_eq!(status(&answer), 200, "{name}: {}", answer.text());
        let answer = through_agents(&own).await;
        assert_eq!(answer["isError"], false, "{name}: {answer}");
    }
    // Nor through what the administration's page shows.
    let actor = |agent| {
        let origin = Origin::testing(Bearer::Token, false);
        Actor::user(ada.id).from_origin(match agent {
            Some(agent) => origin.testing_agent(agent),
            None => origin,
        })
    };
    let shown =
        |actor: Actor| async move { corlith_kernel::imports::page::runs(ctx, &actor).await };
    assert!(shown(actor(None)).await.is_ok());
    let refused = shown(actor(Some(helper.id))).await.expect_err("refused");
    assert!(matches!(refused, corlith_core::Error::AccessDenied(_)));
}

/// Seventy-second review BM8: a repeat under the same `Idempotency-Key` changes nothing and costs
/// none of the day's changes.
#[corlith_db::test]
async fn bm8_a_repeat_gives_its_change_back(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = ada(ctx).await;
    let few = Budgets {
        changes_per_day: 2,
        ..Budgets::default()
    };
    let helper = agent(ctx, &ada, few).await;
    let held = token(ctx, &helper, &SCOPE).await;
    let keyed = || async {
        let request = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/types/note/items")
            .header("authorization", format!("Bearer {held}"))
            .header("content-type", "application/json")
            .header("idempotency-key", "one")
            .body(Body::from(json!({ "title": "One" }).to_string()))
            .expect("request");
        TestClient::new(app.router())
            .send_without_xsrf(request)
            .await
    };
    for repeat in 0..4 {
        let answer = keyed().await;
        assert_eq!(status(&answer), 201, "{repeat}: {}", answer.text());
        let replayed = answer.headers.contains_key("idempotent-replayed");
        assert_eq!(replayed, repeat > 0);
        let used = agents::used(ctx, helper.id).await.expect("used");
        assert_eq!(used.changes, 1, "after {repeat} repeats");
    }
    assert_eq!(status(&write(&app, &held, "Two").await), 201);
    assert_eq!(status(&write(&app, &held, "Three").await), 429);
}

/// The one record of `action` once it is there: the follow-ups of a write are carried out after
/// it.
async fn eventually(ctx: &AppContext, action: &str) -> governance::AuditEntry {
    for _ in 0..400 {
        if let Some(record) = records(ctx, action).await.into_iter().next() {
            return record;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("no record of {action}");
}

/// Exploit (seventy-second review BM3): what follows from an agent's save was recorded as its
/// owner's own doing: an address pushed out of an item's history, and a publication called off.
/// And its save took the owner's schedule along, so that what the owner never saw was published.
#[corlith_db::test]
async fn bm3_what_follows_from_an_agents_save_names_the_agent(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = ada(ctx).await;
    let operator = Actor::testing_operator();
    let mut settings = ctx.paths.settings().await.expect("settings");
    settings.redirects_per_item = 1;
    paths::save_settings(ctx, &operator, settings)
        .await
        .expect("saved");
    paths::save_pattern(ctx, &operator, "content", "note", "{title}", "", "")
        .await
        .expect("pattern");
    role(ctx, "planner", &[PUBLISHING_SCHEDULE]).await;
    ctx.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            ada.id,
            ["writer", "planner"],
        )
        .await
        .expect("roles");
    let helper = agent(ctx, &ada, Budgets::default()).await;
    let held = token(ctx, &helper, &SCOPE).await;
    let update = |id: Uuid, title: &'static str| {
        let (app, held) = (&app, &held);
        async move {
            let input = json!({ "type": "note", "id": id, "title": title });
            let answer = tool(app, held, "content.update", &input).await;
            assert_eq!(status(&answer), 200, "{}", answer.text());
        }
    };
    let made = |title: &'static str| {
        let (app, held) = (&app, &held);
        async move {
            let made = write(app, held, title).await;
            assert_eq!(status(&made), 201, "{}", made.text());
            Uuid::try_parse(made.json()["item"]["id"].as_str().expect("id")).expect("uuid")
        }
    };
    let by_the_agent = |record: &governance::AuditEntry| {
        assert_eq!(record.actor_kind, "agent", "{record:?}");
        assert_eq!(record.actor_id, Some(helper.id.to_string()));
        assert_eq!(record.actor_name, "ada-helper (agent of ada)");
    };

    // Two renames of a published note, one old address kept: the first is pushed out.
    let note = made("First").await;
    let id = json!({ "type": "note", "id": note });
    let answer = tool(&app, &held, "content.publish", &id).await;
    assert_eq!(status(&answer), 200, "{}", answer.text());
    update(note, "Second").await;
    update(note, "Third").await;
    let evicted = eventually(ctx, "paths.alias.evict").await;
    by_the_agent(&evicted);
    assert_eq!(evicted.summary["by"], json!(ada.id), "for whom");
    assert!(evicted.summary.get("actor").is_none(), "in its columns");

    // Ada's schedule: the agent's save leaves it at what Ada saw; its unpublishing calls it off.
    let plan = |id: Uuid| async move {
        let ada = ctx.access.principal_for(Some(ada.id)).await.expect("ada");
        let owner = Actor::unattended(ada.user_id().expect("an account"));
        let seen = ctx.entities.get_raw(id).await.expect("item").revision_id;
        let at = chrono::Utc::now() + chrono::TimeDelta::hours(1);
        let action = schedule::Action::Publish;
        let content = name("content");
        schedule::set(
            ctx,
            &ada,
            &owner,
            &content,
            id,
            action,
            Some(at),
            Some(seen),
        )
        .await
        .expect("set");
        seen
    };
    let base = |id: Uuid| async move {
        let pending = schedule::pending_for(ctx, id).await.expect("read");
        pending.first().and_then(|schedule| schedule.base_revision)
    };
    let draft = made("Draft").await;
    let seen = plan(draft).await;
    update(draft, "Draft, by the agent").await;
    assert_eq!(base(draft).await, Some(seen), "not taken along");
    plan(note).await;
    let stored = ctx.entities.get_raw(note).await.expect("item").revision_id;
    let unpublish = json!({ "published": false });
    let path = format!("/types/note/items/{note}");
    let answer = change(&app, Method::PATCH, &path, &held, stored, &unpublish).await;
    assert_eq!(status(&answer), 200, "{}", answer.text());
    assert_eq!(base(note).await, None, "called off");
    by_the_agent(&eventually(ctx, "content.schedule.cancel").await);
}

/// Seventy-fourth review BO5: a publish schedule stays at what its owner saw whichever way an agent
/// saves the item (the web API, a revert, a translation), and when a save in the owner's name was
/// made outside any request. The owner's own save through the web API moves it along.
#[corlith_db::test]
async fn bo5_a_schedule_follows_only_what_its_owner_saved_in_a_request(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = ada(ctx).await;
    role(ctx, "planner", &[PUBLISHING_SCHEDULE]).await;
    ctx.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            ada.id,
            ["writer", "planner"],
        )
        .await
        .expect("roles");
    let mut languages = LanguageSettings::default();
    languages.languages.push(Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    language::save_settings(ctx, &Actor::testing_operator(), languages)
        .await
        .expect("languages");
    let helper = agent(ctx, &ada, Budgets::default()).await;
    let held = token(ctx, &helper, &SCOPE).await;
    let own = own_token(ctx, &ada, &SCOPE).await;
    let owner = ctx.access.principal_for(Some(ada.id)).await.expect("ada");
    let now = |id: Uuid| async move { ctx.entities.get_raw(id).await.expect("item").revision_id };
    let plan = |id: Uuid| {
        let owner = &owner;
        async move {
            schedule::set(
                ctx,
                owner,
                &Actor::unattended(ada.id),
                &name("content"),
                id,
                schedule::Action::Publish,
                Some(chrono::Utc::now() + chrono::TimeDelta::hours(1)),
                Some(now(id).await),
            )
            .await
            .expect("set");
        }
    };
    let base = |id: Uuid| async move {
        let pending = schedule::pending_for(ctx, id).await.expect("read");
        assert_eq!(pending.len(), 1);
        pending[0].base_revision
    };

    let made = write(&app, &own, "Draft").await;
    assert_eq!(status(&made), 201, "{}", made.text());
    let note = Uuid::try_parse(made.json()["item"]["id"].as_str().expect("id")).expect("uuid");
    let first = now(note).await;
    plan(note).await;

    // Ada herself, with a token of her own: moved along, so what follows is about who saves.
    let path = format!("/types/note/items/{note}");
    let title = |title: &str| json!({ "title": title });
    let by_ada = change(&app, Method::PATCH, &path, &own, first, &title("By Ada")).await;
    assert_eq!(status(&by_ada), 200, "{}", by_ada.text());
    let seen = now(note).await;
    assert_ne!(seen, first);
    assert_eq!(base(note).await, Some(seen), "her own save");

    // The web API's update, by her agent.
    let answer = change(&app, Method::PATCH, &path, &held, seen, &title("Agent's")).await;
    assert_eq!(status(&answer), 200, "{}", answer.text());
    let theirs = now(note).await;
    assert_ne!(theirs, seen);
    assert_eq!(base(note).await, Some(seen), "an update");

    // A revert, from a version Ada saw again.
    plan(note).await;
    let back = json!({ "type": "note", "id": note, "revision": first });
    let answer = tool(&app, &held, "content.revert", &back).await;
    assert_eq!(status(&answer), 200, "{}", answer.text());
    assert_ne!(now(note).await, theirs);
    assert_eq!(base(note).await, Some(theirs), "a revert");

    // A translation, which has a schedule of its own.
    let path = format!("{path}/translations/fr");
    let answer = call(&app, Method::PUT, &path, &own, &title("Brouillon")).await;
    assert_eq!(status(&answer), 201, "{}", answer.text());
    let id = answer.json()["translation"]["id"].clone();
    let french = Uuid::try_parse(id.as_str().expect("id")).expect("uuid");
    let seen = now(french).await;
    plan(french).await;
    let answer = change(&app, Method::PUT, &path, &held, seen, &title("Par l'agent")).await;
    assert_eq!(status(&answer), 200, "{}", answer.text());
    assert_ne!(now(french).await, seen);
    assert_eq!(base(french).await, Some(seen), "a translation");

    // Work that lost its request says so in the record, and names no agent it may have come from.
    plan(note).await;
    let stored = ctx.entities.get_raw(note).await.expect("item");
    let edit = EntityEdit {
        title: "Later".to_owned(),
        published: false,
        fields: stored.fields.clone(),
    };
    let saved = ctx
        .entity_access
        .update(&owner, note, stored.revision_id, edit);
    let saved = saved.await.expect("saved");
    assert_ne!(saved.revision_id, stored.revision_id);
    assert_eq!(base(note).await, Some(stored.revision_id), "no request");
}
