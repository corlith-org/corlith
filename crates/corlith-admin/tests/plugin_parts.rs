//! What packages draw, fill and do in the administration, through the whole HTTP stack and
//! real guests (`scribe`, `courier`): panels, cards, list columns and actions, each held to
//! what the person asking may see and change; the chosen text format; and signing in at the
//! provider of a connection, whose answer cannot be forged, replayed, kept too long or handed
//! to somebody else.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::http::{Method, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::*;
use corlith_cache::ManualClock;
use corlith_db::Db;
use corlith_entity::{EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_http::testing::TestClient;
use corlith_kernel::governance::Actor;
use corlith_kernel::governance::plugins::{enable, install, save_settings, uninstall};
use corlith_kernel::plugin_outside::Outbound;
use corlith_kernel::plugin_outside::connections::CALLBACK;
use corlith_kernel::{App, AppContext};
use corlith_plugin::testing::{example_guest, examples_dir};
use corlith_plugin::{
    HostName, OutboundRequest, OutboundResponse, Package, PluginPrincipal, PluginRequest,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// The provider and the service behind it.
#[derive(Debug, Default)]
struct Provider {
    /// What the token endpoint answers next.
    next: Mutex<Vec<(u16, Value)>>,
    asked: Mutex<Vec<OutboundRequest>>,
    /// Whether the service repeats what it is sent.
    echo: Mutex<bool>,
}

impl Provider {
    fn answer(&self, status: u16, body: Value) {
        self.next.lock().expect("lock").push((status, body));
    }

    fn asked(&self) -> Vec<OutboundRequest> {
        std::mem::take(&mut *self.asked.lock().expect("lock"))
    }
}

fn header<'a>(request: &'a OutboundRequest, name: &str) -> &'a str {
    let mut headers = request.headers.iter();
    let found = headers.find(|(header, _)| header == name);
    found.map_or("", |(_, value)| value.as_str())
}

#[async_trait]
impl Outbound for Provider {
    async fn resolve(&self, _host: &HostName) -> corlith_core::Result<Vec<IpAddr>> {
        Ok(vec!["93.184.216.34".parse().expect("an address")])
    }

    async fn fetch(&self, request: OutboundRequest) -> corlith_core::Result<OutboundResponse> {
        let (status, body) = if request.url.starts_with("https://id.example.com/token") {
            let mut next = self.next.lock().expect("lock");
            assert!(
                !next.is_empty(),
                "the token endpoint was asked unexpectedly"
            );
            next.remove(0)
        } else if *self.echo.lock().expect("lock") {
            (
                200,
                json!({ "you_sent": header(&request, "authorization") }),
            )
        } else {
            (200, json!({ "events": 3 }))
        };
        self.asked.lock().expect("lock").push(request);
        Ok(OutboundResponse {
            status,
            headers: Vec::new(),
            body: body.to_string().into_bytes(),
        })
    }
}

async fn site(db: Db, provider: &Arc<Provider>, clock: &Arc<ManualClock>) -> App {
    let (provider, clock) = (Arc::clone(provider), Arc::clone(clock));
    app_with(db, move |builder| {
        builder
            .outbound(provider)
            .clock(clock)
            .settings(|settings| {
                settings.plugins.allow_unsigned = true;
                settings.plugins.call_timeout_ms = 60_000;
            })
    })
    .await
}

async fn plain_site(db: Db) -> App {
    let clock = ManualClock::new(chrono::Utc::now());
    site(db, &Arc::default(), &clock).await
}

fn package(guest: &str, adjust: impl Fn(String) -> String) -> Vec<u8> {
    let manifest = examples_dir().join(guest).join("plugin.toml");
    let manifest = std::fs::read_to_string(manifest).expect("manifest");
    let wasm = example_guest(guest).unwrap_or_else(|error| panic!("{error}"));
    Package::new(adjust(manifest).into_bytes(), wasm)
        .expect("a package")
        .to_archive()
        .expect("packs")
}

async fn hire(ctx: &AppContext, guest: &str) {
    let operator = Actor::testing_operator();
    let package = package(guest, |manifest| manifest);
    let installed = install(ctx, &operator, &package).await.expect("installs");
    let granted: BTreeSet<_> = installed.manifest.capabilities.iter().cloned().collect();
    let consent = &installed.consent_sha256;
    enable(ctx, &operator, None, &name(guest), granted, consent, &[])
        .await
        .expect("enables");
}

async fn tell(ctx: &AppContext, guest: &str, call: Value) -> Value {
    let request = PluginRequest {
        method: "POST".into(),
        path: "call".into(),
        body: call.to_string().into_bytes(),
        principal: PluginPrincipal {
            user_id: None,
            permissions: BTreeSet::from([format!("plugin.{guest}.call")]),
        },
        ..PluginRequest::default()
    };
    let response = ctx.plugins.handle_request(&name(guest), request).await;
    serde_json::from_slice(&response.expect("answers").body).expect("JSON")
}

async fn post(client: &mut TestClient, path: &str, body: &Value) -> (StatusCode, Value) {
    let request = axum::http::Request::builder()
        .method(Method::POST)
        .uri(path)
        .header("content-type", "application/json")
        .header("accept", "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .expect("request");
    let response = client.send(request).await;
    let body = serde_json::from_str(&response.text()).unwrap_or(Value::Null);
    (response.status, body)
}

const EDITOR: [&str; 6] = [
    "admin.access",
    "content.story.create",
    "content.story.edit_own",
    "content.view_published",
    "content.view_unpublished",
    "plugin.scribe.call",
];

async fn story(ctx: &AppContext, title: &str, published: bool, owner: Option<Uuid>) -> Uuid {
    let data = EntityData::new(title)
        .published(published)
        .owner(owner)
        .field("summary", json!("Short"));
    let new = NewEntity::new(name("content"), name("story"), data);
    let made = ctx.entities.create(new, RevisionMeta::default()).await;
    made.expect("a story").id
}

async fn story_type(ctx: &AppContext) {
    let story = Subtype::new(name("content"), name("story"), "Story").with_field(
        FieldDefinition::new(name("summary"), "Summary", name("text")),
    );
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), story)
        .await
        .expect("subtype");
}

#[corlith_db::test]
async fn panels_columns_and_actions_go_by_what_the_person_may_do(db: Db) {
    let app = plain_site(db).await;
    let ctx = app.context();
    story_type(ctx).await;
    hire(ctx, "scribe").await;
    role(ctx, "editor", &EDITOR).await;
    role(ctx, "reader", &["admin.access", "content.view_published"]).await;
    let eddie = user(ctx, "eddie", &["editor"]).await;
    user(ctx, "rita", &["reader"]).await;
    let mine = story(ctx, "Mine", true, Some(eddie.id)).await;
    let draft = story(ctx, "Draft", false, None).await;
    let mut eddie = login(&app, "eddie").await;
    let mut rita = login(&app, "rita").await;

    // The pages say which parts there are.
    let form = page(
        &mut eddie,
        &format!("/admin/content/content/{mine}/edit"),
        "Admin/Content/Form",
    )
    .await;
    assert_eq!(form.props["panels"][0]["name"], "check");
    assert_eq!(form.props["panels"][0]["plugin_name"], "Scribe fixture");
    let list = page(&mut eddie, "/admin/content/content", "Admin/Content/Index").await;
    assert_eq!(list.props["columns"][0]["title"], "Score");
    assert_eq!(list.props["actions"][0]["confirm"], "Check these again?");

    // A panel sees the draft in the form, and no field the person does not have.
    let panel = "/admin/plugin-parts/scribe/panels/check";
    let draft_of = |id: Uuid| {
        json!({ "entity_type": "content", "subtype": "story", "id": id, "title": "Edited",
            "fields": { "summary": "Longer", "owner_id": "x" } })
    };
    let (status, drawn) = post(&mut eddie, panel, &draft_of(mine)).await;
    assert_eq!(status, StatusCode::OK, "{drawn}");
    assert_eq!(drawn["proposals"][0]["value"], "Short");
    let told = tell(ctx, "scribe", json!({"do": "asked"})).await;
    assert_eq!(told["ok"]["title"], "Edited");
    assert_eq!(told["ok"]["fields"], json!({ "summary": "Longer" }));
    assert_eq!(
        ctx.entities.get_raw(mine).await.expect("there").title,
        "Mine"
    );
    // Not of an item they may not edit, nor by somebody who edits nothing.
    assert_eq!(
        post(&mut eddie, panel, &draft_of(draft)).await.0,
        StatusCode::FORBIDDEN
    );
    assert_ne!(
        post(&mut rita, panel, &draft_of(mine)).await.0,
        StatusCode::OK
    );
    let missing = "/admin/plugin-parts/scribe/panels/other";
    assert_eq!(
        post(&mut eddie, missing, &draft_of(mine)).await.0,
        StatusCode::NOT_FOUND
    );

    // A column hears only of what the person may view.
    let both = json!({ "entity_type": "content", "ids": [mine, draft] });
    let column = "/admin/plugin-parts/scribe/columns/score";
    let (status, cells) = post(&mut rita, column, &both).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cells["cells"], json!({ mine.to_string(): "good" }));

    // An action is refused as a whole for one item they may not edit.
    let action = "/admin/plugin-parts/scribe/actions/recheck";
    assert_eq!(
        post(&mut eddie, action, &both).await.0,
        StatusCode::FORBIDDEN
    );
    let one = json!({ "entity_type": "content", "ids": [mine] });
    assert_eq!(post(&mut rita, action, &one).await.0, StatusCode::FORBIDDEN);
    assert_eq!(
        ctx.entities.get_raw(mine).await.expect("there").title,
        "Mine"
    );
    let (status, answer) = post(&mut eddie, action, &one).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["done"], json!([mine]));
    assert_eq!(
        ctx.entities.get_raw(mine).await.expect("there").title,
        "Checked"
    );

    // Without the CSRF token nothing is done.
    let request = axum::http::Request::builder()
        .method(Method::POST)
        .uri(action)
        .header("content-type", "application/json")
        .body(axum::body::Body::from(one.to_string()))
        .expect("request");
    let forged = eddie.send_without_xsrf(request).await;
    assert!(!forged.status.is_success(), "{}", forged.status);
}

#[corlith_db::test]
async fn a_card_is_drawn_once_for_everyone_who_may_see_it(db: Db) {
    let app = plain_site(db).await;
    let ctx = app.context();
    hire(ctx, "scribe").await;
    role(ctx, "editor", &EDITOR[..1]).await;
    role(ctx, "scorer", &["admin.access", "plugin.scribe.call"]).await;
    for (person, role) in [("eddie", "editor"), ("sam", "scorer"), ("sue", "scorer")] {
        user(ctx, person, &[role]).await;
    }
    let (mut eddie, mut sam, mut sue) = (
        login(&app, "eddie").await,
        login(&app, "sam").await,
        login(&app, "sue").await,
    );
    let hidden = page(&mut eddie, "/admin", "Admin/Dashboard").await;
    assert_eq!(hidden.props["cards"], json!([]));
    let shown = page(&mut sam, "/admin", "Admin/Dashboard").await;
    assert_eq!(shown.props["cards"][0]["title"], "Scores");
    let card = "/admin/plugin-parts/scribe/cards/scores";
    assert_eq!(eddie.get(card).await.status, StatusCode::NOT_FOUND);
    for client in [&mut sam, &mut sue] {
        let response = client.get(card).await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.text());
        let drawn: Value = serde_json::from_str(&response.text()).expect("JSON");
        assert_eq!(drawn["document"]["title"], "Drawn 1");
        // What the site says around a chart is in it, not its key.
        assert_eq!(
            drawn["document"]["words"]["chart-data"],
            "Show the data as a table"
        );
    }
}

// -- connections ----------------------------------------------------------------------------

struct Linked {
    app: App,
    provider: Arc<Provider>,
    clock: Arc<ManualClock>,
    root: TestClient,
}

async fn linked(db: Db) -> Linked {
    let provider: Arc<Provider> = Arc::default();
    let clock = ManualClock::new(chrono::Utc::now());
    let app = site(db, &provider, &clock).await;
    let ctx = app.context();
    admin(ctx).await;
    hire(ctx, "courier").await;
    let values = BTreeMap::from([
        ("client_id".to_owned(), json!("site:1")),
        ("client_secret".to_owned(), json!("s3cret/+")),
    ]);
    save_settings(
        ctx,
        &Actor::testing_operator(),
        None,
        &name("courier"),
        &values,
    )
    .await
    .expect("saves");
    let root = login(&app, "root").await;
    Linked {
        app,
        provider,
        clock,
        root,
    }
}

const CONNECT: &str = "/admin/plugins/courier/connections/calendar";

/// Begin to sign in; the provider's address with its query.
async fn begin(client: &mut TestClient) -> BTreeMap<String, String> {
    let response = client.inertia_json(Method::POST, CONNECT, &json!({})).await;
    let to = response.header("x-inertia-location");
    let to = to.unwrap_or_else(|| panic!("{}: {}", response.status, response.text()));
    let query = to
        .strip_prefix("https://id.example.com/authorize?")
        .expect(to);
    let pairs = query.split('&').filter_map(|pair| pair.split_once('='));
    pairs.map(|(k, v)| (k.to_owned(), v.to_owned())).collect()
}

fn tokens(access: &str, refresh: Option<&str>, secs: u64) -> Value {
    json!({ "access_token": access, "token_type": "Bearer", "refresh_token": refresh,
        "expires_in": secs })
}

async fn state(ctx: &AppContext) -> Value {
    tell(ctx, "courier", json!({ "do": "state" })).await["ok"].take()
}

fn call_service() -> Value {
    json!({ "do": "fetch", "url": "https://api.example.com/events" })
}

#[corlith_db::test]
async fn an_administrator_signs_in_and_the_package_never_sees_the_token(db: Db) {
    let mut at = linked(db).await;
    let ctx = at.app.context();
    assert_eq!(state(ctx).await, "none");
    assert_eq!(
        tell(ctx, "courier", call_service()).await["error"],
        "unavailable"
    );
    let query = begin(&mut at.root).await;
    assert_eq!(query["response_type"], "code");
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(query["client_id"], "site%3A1");
    assert_eq!(query["scope"], "events.read+events.write");
    assert!(query["redirect_uri"].ends_with("%2Fadmin%2Fplugin-connections%2Fanswer"));

    at.provider
        .answer(200, tokens("access-token-1", Some("refresh-1"), 3600));
    let back = format!("{CALLBACK}?code=c0de&state={}", query["state"]);
    let response = at.root.get(&back).await;
    assert_eq!(
        response.location(),
        Some("/admin/plugins/courier"),
        "{}",
        response.text()
    );
    let asked = at.provider.asked();
    let form = String::from_utf8(asked[0].body.clone()).expect("a form");
    let form: BTreeMap<&str, &str> = form.split('&').filter_map(|p| p.split_once('=')).collect();
    assert_eq!(
        (form["grant_type"], form["code"]),
        ("authorization_code", "c0de")
    );
    assert_eq!(form["redirect_uri"], query["redirect_uri"]);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(form["code_verifier"].as_bytes()));
    assert_eq!(challenge, query["code_challenge"]);
    assert!(header(&asked[0], "authorization").starts_with("Basic "));
    assert_eq!(state(ctx).await, "connected");

    // The package's request carries it; the package is given only the answer.
    let answer = tell(ctx, "courier", call_service()).await;
    assert_eq!(answer["ok"]["body"], "{\"events\":3}", "{answer}");
    let sent = at.provider.asked();
    assert_eq!(header(&sent[0], "authorization"), "Bearer access-token-1");
    *at.provider.echo.lock().expect("lock") = true;
    let echoed = tell(ctx, "courier", call_service()).await;
    assert_eq!(echoed["error"], "unavailable");
    assert!(!echoed.to_string().contains("access-token-1"));
    *at.provider.echo.lock().expect("lock") = false;
    let mut elsewhere = call_service();
    elsewhere["url"] = json!("https://evil.example.com/");
    at.provider.asked();
    assert!(tell(ctx, "courier", elsewhere).await["error"].is_string());
    let mut own_header = call_service();
    own_header["header"] = json!("Authorization");
    assert_eq!(tell(ctx, "courier", own_header).await["error"], "invalid");
    assert!(at.provider.asked().is_empty());

    // Neither the table nor a page holds it in the clear.
    let rows: Vec<(String,)> = ctx
        .db
        .fetch_all(
            &corlith_db::sea_query::Query::select()
                .column("sealed")
                .from("plugin_connections")
                .to_owned(),
        )
        .await
        .expect("reads");
    assert!(rows.len() == 1 && !rows[0].0.contains("access-token"));
    let shown = common::plugins(&mut at.root).await;
    let text = json!(shown.props).to_string();
    assert_eq!(
        shown.props["connections"]["courier"][0]["state"],
        "connected"
    );
    for secret in ["access-token-1", "refresh-1", "s3cret"] {
        assert!(!text.contains(secret), "{secret} is on the page");
    }

    // Renewed when it ends, keeping the refresh token; over when the provider says so.
    at.clock.advance(std::time::Duration::from_secs(3600));
    at.provider
        .answer(200, tokens("access-token-2", None, 3600));
    tell(ctx, "courier", call_service()).await;
    let sent = at.provider.asked();
    assert!(String::from_utf8_lossy(&sent[0].body).contains("refresh_token=refresh-1"));
    assert_eq!(header(&sent[1], "authorization"), "Bearer access-token-2");
    at.clock.advance(std::time::Duration::from_secs(3600));
    at.provider.answer(400, json!({ "error": "invalid_grant" }));
    assert_eq!(
        tell(ctx, "courier", call_service()).await["error"],
        "unavailable"
    );
    assert_eq!(state(ctx).await, "ended");

    // Nothing of it stays when the package goes.
    let operator = Actor::testing_operator();
    corlith_kernel::governance::plugins::disable(ctx, &operator, None, &name("courier"), None)
        .await
        .expect("disables");
    uninstall(ctx, &operator, None, &name("courier"), None)
        .await
        .expect("uninstalls");
    let left: Vec<(String,)> = ctx
        .db
        .fetch_all(
            &corlith_db::sea_query::Query::select()
                .column("name")
                .from("plugin_connections")
                .to_owned(),
        )
        .await
        .expect("reads");
    assert!(left.is_empty());
}

#[corlith_db::test]
async fn attack_an_answer_is_neither_forged_replayed_late_nor_somebody_elses(db: Db) {
    let mut at = linked(db).await;
    let ctx = at.app.context();
    user(ctx, "mallory", &["administrator"]).await;
    role(ctx, "editor", &["admin.access"]).await;
    user(ctx, "eddie", &["editor"]).await;
    let mut mallory = login(&at.app, "mallory").await;
    let mut eddie = login(&at.app, "eddie").await;

    // Only who administers plugins begins or finishes.
    let refused = eddie.inertia_json(Method::POST, CONNECT, &json!({})).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(
        eddie
            .get(&format!("{CALLBACK}?code=c&state=s"))
            .await
            .status,
        StatusCode::FORBIDDEN
    );

    let back = |state: &str| format!("{CALLBACK}?code=c0de&state={state}");
    // Forged, or somebody else's. (The provider here fails the test if it is asked at all.)
    let query = begin(&mut at.root).await;
    at.root.get(&back("forged")).await;
    mallory.get(&back(&query["state"])).await;
    assert_eq!(state(ctx).await, "none");
    // Late.
    at.clock.advance(std::time::Duration::from_secs(601));
    at.root.get(&back(&query["state"])).await;
    assert_eq!(state(ctx).await, "none");
    // Refused at the provider: no code, and the attempt is spent.
    let query = begin(&mut at.root).await;
    at.root
        .get(&format!(
            "{CALLBACK}?error=access_denied&state={}",
            query["state"]
        ))
        .await;
    at.root.get(&back(&query["state"])).await;
    assert_eq!(state(ctx).await, "none");
    assert!(at.provider.asked().is_empty());

    // Replayed after it was good once.
    let query = begin(&mut at.root).await;
    at.provider
        .answer(200, tokens("access-token-1", None, 3600));
    at.root.get(&back(&query["state"])).await;
    assert_eq!(state(ctx).await, "connected");
    at.provider.asked();
    at.root.get(&back(&query["state"])).await;
    assert!(at.provider.asked().is_empty());

    // Ended by the administrator.
    let ended = at
        .root
        .inertia_json(Method::DELETE, CONNECT, &json!({}))
        .await;
    assert_redirect(&ended, 303, "/admin/plugins/courier");
    assert_eq!(state(ctx).await, "none");
}
