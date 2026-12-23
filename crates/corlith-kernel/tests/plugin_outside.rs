//! Mail and other services of packages (interface 0.3) through a real guest,
//! `examples/plugins/courier`: whom a message reaches and what the package learns of it,
//! configured hosts and imported pictures, and the core's own link check. (Connections need an
//! administrator's session: `corlith-admin/tests/plugin_parts.rs`.)

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use corlith_auth::{NewRole, NewUser, User, UserStatus};
use corlith_cache::ManualClock;
use corlith_db::Db;
use corlith_entity::{EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::{Actor, plugins::save_settings, set_user_status};
use corlith_kernel::plugin_outside::{Outbound, links, mail, senders};
use corlith_kernel::plugin_personal::{erase, export};
use corlith_kernel::{App, AppContext};
use corlith_mail::testing::MemoryTransport;
use corlith_plugin::testing::{example_guest, examples_dir};
use corlith_plugin::{HostName, OutboundRequest, OutboundResponse, Package};
use serde_json::{Value, json};
use uuid::Uuid;

mod common_clerk;
use common_clerk::{app_with, done, id, install_and_enable, refused, tell};

/// Other servers: what each address answers, and what was asked.
#[derive(Debug, Default)]
struct Web {
    answers: Mutex<BTreeMap<String, OutboundResponse>>,
    asked: Mutex<Vec<OutboundRequest>>,
}

impl Web {
    fn say(&self, url: &str, status: u16, headers: &[(&str, &str)], body: &[u8]) {
        let headers = headers.iter().map(|(n, v)| ((*n).into(), (*v).into()));
        let answer = OutboundResponse {
            status,
            headers: headers.collect(),
            body: body.to_vec(),
        };
        self.answers
            .lock()
            .expect("lock")
            .insert(url.into(), answer);
    }

    fn asked(&self) -> Vec<String> {
        let asked = std::mem::take(&mut *self.asked.lock().expect("lock"));
        let line = |one: OutboundRequest| format!("{} {}", one.method, one.url);
        asked.into_iter().map(line).collect()
    }
}

#[async_trait]
impl Outbound for Web {
    async fn resolve(&self, host: &HostName) -> corlith_core::Result<Vec<IpAddr>> {
        let inside = host.as_str().starts_with("inside.");
        let ip = if inside { "10.0.0.7" } else { "93.184.216.34" };
        Ok(vec![ip.parse().expect("an address")])
    }

    async fn fetch(&self, request: OutboundRequest) -> corlith_core::Result<OutboundResponse> {
        let answer = self
            .answers
            .lock()
            .expect("lock")
            .get(&request.url)
            .cloned();
        self.asked.lock().expect("lock").push(request);
        answer.ok_or_else(|| corlith_core::Error::plugin("no answer"))
    }
}

struct Site {
    app: App,
    sent: MemoryTransport,
    web: Arc<Web>,
    clock: Arc<ManualClock>,
}

fn courier() -> Vec<u8> {
    let manifest = std::fs::read(examples_dir().join("courier/plugin.toml")).expect("manifest");
    let wasm = example_guest("courier").unwrap_or_else(|error| panic!("{error}"));
    let package = Package::new(manifest, wasm).expect("a package");
    package.to_archive().expect("packs")
}

async fn site(db: Db, per_hour: u64) -> Site {
    let (sent, web) = (MemoryTransport::new(), Arc::new(Web::default()));
    let clock = ManualClock::new(chrono::Utc::now());
    let (transport, network, time) = (sent.clone(), Arc::clone(&web), Arc::clone(&clock));
    let app = app_with(db, move |builder| {
        builder
            .mail_transport(Arc::new(transport))
            .outbound(network)
            .clock(time)
            .settings(move |settings| settings.plugins.quotas.mail_per_hour = per_hour)
    })
    .await;
    install_and_enable(app.context(), "courier", &courier()).await;
    Site {
        app,
        sent,
        web,
        clock,
    }
}

async fn person(ctx: &AppContext, name: &str, role: Option<&str>) -> User {
    let by = corlith_auth::testing::authorized();
    let address = format!("{name}@example.com");
    let new = NewUser::new(name, address, "correct horse battery staple");
    let user = ctx.users.create(&by, new).await.expect("user");
    if let Some(role) = role {
        ctx.users
            .assign_roles(&by, user.id, [role])
            .await
            .expect("roles");
    }
    user
}

fn letter(recipient: Value) -> Value {
    json!({ "recipient": recipient, "mail": {
        "to": "", "subject": "Hello", "body": [{ "type": "text", "text": "Hi" }],
    }})
}

fn deliver(delivery: Value) -> Value {
    json!({ "do": "deliver", "delivery": delivery })
}

async fn post(ctx: &AppContext) {
    let runner = InlineRunner::new(ctx.jobs.jobs().clone());
    runner.run_queue("mail").await.expect("runs");
}

/// A message to a role reaches each of its people alone, and the package learns nothing of
/// them: not who, not how many, not that one is blocked or that the role is empty.
#[corlith_db::test]
async fn attack_a_message_to_a_role_tells_nothing_of_its_readers(db: Db) {
    let site = site(db, 4).await;
    let ctx = site.app.context();
    let by = corlith_auth::testing::authorized();
    for role in ["staff", "nobody"] {
        let role = NewRole {
            name: role.into(),
            label: role.into(),
            ..NewRole::default()
        };
        ctx.roles.create(&by, role).await.expect("role");
    }
    let mut people = Vec::new();
    for name in ["ann", "ben", "cyd"] {
        people.push(person(ctx, name, Some("staff")).await);
    }
    let blocked = UserStatus::Blocked;
    set_user_status(ctx, &Actor::testing_operator(), people[2].id, blocked)
        .await
        .expect("blocked");

    let role = |name: &str| deliver(letter(json!({ "to": "role", "name": name })));
    let account = |id: Uuid| deliver(letter(json!({ "to": "account", "id": id })));
    let mut answers = Vec::new();
    // Four messages, whatever the number of readers: the quota says nothing of it either.
    for call in [
        role("staff"),
        role("nobody"),
        account(people[2].id),
        account(Uuid::now_v7()),
    ] {
        let answer = done(ctx, "courier", call).await;
        let id = answer.as_str().expect("only an id").to_owned();
        assert!(Uuid::parse_str(&id).is_ok(), "{id}");
        answers.push(id);
    }
    assert_eq!(refused(ctx, "courier", role("nobody")).await, "limit");
    post(ctx).await;
    let mut readers: Vec<Vec<String>> = Vec::new();
    for email in site.sent.sent() {
        readers.push(
            email
                .recipients()
                .map(|to| to.address().to_owned())
                .collect(),
        );
    }
    readers.sort();
    assert_eq!(readers, [["ann@example.com"], ["ben@example.com"]]);

    // One end for each message, and the same for all of them.
    assert_eq!(mail::tell_results(ctx).await.expect("tells"), 4);
    for message in &answers {
        let call = json!({ "do": "results", "message": message });
        let mut result = done(ctx, "courier", call).await;
        result["at"].take();
        assert_eq!(
            result,
            json!({ "at": null, "message": message, "result": "sent" })
        );
    }
    assert_eq!(mail::tell_results(ctx).await.expect("tells"), 0, "once");
}

#[corlith_db::test]
async fn a_message_carries_files_and_copies_but_no_forged_sender(db: Db) {
    let site = site(db, 50).await;
    let ctx = site.app.context();
    site.web.say(
        "https://pictures.example.com/a.png",
        200,
        &[],
        &corlith_media_png(),
    );
    let import = json!({ "do": "import", "url": "https://pictures.example.com/a.png",
        "file": { "name": "a.png", "alt": "A", "private": true } });
    let file = done(ctx, "courier", import).await["id"].clone();
    let mut delivery = letter(json!({ "to": "address", "address": "ann@example.org" }));
    delivery["reply_to"] = json!("ben@example.org");
    delivery["cc"] = json!(["cy@example.org"]);
    delivery["attachments"] = json!([{ "from": "media", "id": file, "name": "picture.png" }]);
    done(ctx, "courier", deliver(delivery.clone())).await;
    post(ctx).await;
    let sent = site.sent.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].attachments.len(), 1);
    assert_eq!(sent[0].attachments[0].filename, "picture.png");
    assert_eq!(sent[0].recipient_count(), 2);

    let with = |key: &str, value: Value| {
        let mut changed = delivery.clone();
        changed[key] = value;
        deliver(changed)
    };
    let sender = with("sender", json!("boss@bank.example"));
    assert_eq!(refused(ctx, "courier", sender).await, "invalid");
    // Another's private file, or none.
    let private = with(
        "attachments",
        json!([{ "from": "media", "id": Uuid::now_v7(), "name": "x.png" }]),
    );
    assert_eq!(refused(ctx, "courier", private).await, "not_found");
    let mut bulk = letter(json!({ "to": "role", "name": "administrator" }));
    bulk["mail"]["bulk"] = json!(true);
    assert!(tell(ctx, "courier", deliver(bulk)).await["error"].is_string());
}

/// A 1 × 1 picture.
fn corlith_media_png() -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
        .expect("base64")
}

/// Pictures come from where the grant says, from public addresses, and are pictures.
#[corlith_db::test]
async fn attack_an_import_follows_no_redirect_and_reaches_nothing_inside(db: Db) {
    let site = site(db, 50).await;
    let (ctx, web) = (site.app.context(), &site.web);
    let at = |path: &str| format!("https://pictures.example.com/{path}");
    web.say(
        &at("away"),
        302,
        &[("location", "https://inside.example.com/x.png")],
        b"",
    );
    web.say(
        &at("page"),
        200,
        &[("content-type", "image/png")],
        b"<svg onload=alert(1)>",
    );
    let import = |url: String| json!({ "do": "import", "url": url, "file": { "name": "a.png", "alt": "", "private": false } });
    assert_eq!(
        refused(ctx, "courier", import(at("away"))).await,
        "unavailable"
    );
    assert_eq!(refused(ctx, "courier", import(at("page"))).await, "invalid");
    assert_eq!(web.asked().len(), 2, "the redirect was not followed");
    let inside = import("https://inside.example.com/x.png".into());
    assert_eq!(refused(ctx, "courier", inside).await, "capability_denied");
    assert!(web.asked().is_empty());

    // The host an administrator typed, and only that; a name leading inside is refused.
    let shop = |host: &str| BTreeMap::from([("shop".to_owned(), json!(host))]);
    let operator = Actor::testing_operator();
    let save = async |host: &str| {
        save_settings(ctx, &operator, None, &id("courier"), &shop(host))
            .await
            .expect("saves");
    };
    let ask = |url: &str| json!({ "do": "configured", "url": url });
    save("shop.example.org").await;
    web.say("https://shop.example.org/stock", 200, &[], b"12");
    let answer = done(ctx, "courier", ask("https://shop.example.org/stock")).await;
    assert_eq!(answer, json!({ "status": 200, "body": "12" }));
    let other = refused(ctx, "courier", ask("https://api.example.com/")).await;
    assert_eq!(other, "capability_denied");
    save("inside.example.org").await;
    web.asked();
    let inside = refused(ctx, "courier", ask("https://inside.example.org/")).await;
    assert_eq!(inside, "capability_denied");
    assert!(web.asked().is_empty(), "nothing was sent to it");
}

/// Every reader of a role's message can have theirs taken out of the queue, long after it was
/// queued, and what the link check copied from content goes with it.
#[corlith_db::test]
async fn an_erased_person_leaves_the_messages_and_links_of_packages(db: Db) {
    let site = site(db, 50).await;
    let ctx = site.app.context();
    let by = corlith_auth::testing::authorized();
    let role = NewRole {
        name: "staff".into(),
        label: "staff".into(),
        ..NewRole::default()
    };
    ctx.roles.create(&by, role).await.expect("role");
    let people = ["ann", "ben", "cyd"];
    for name in people {
        person(ctx, name, Some("staff")).await;
    }
    let to_all = letter(json!({ "to": "role", "name": "staff" }));
    done(ctx, "courier", deliver(to_all)).await;
    make_stories(ctx).await;
    let written = |to: &str| format!("<p><a href=\"https://good.example.org/?to={to}\">a</a></p>");
    let item = story(ctx, "Letters", true, &written("ben%40example.com")).await;
    links::check(ctx).await.expect("checks");
    rewrite(ctx, item, &written("zoe%40example.com")).await;
    // Later the package has been told, and what was remembered for the hour is gone.
    site.clock
        .advance(std::time::Duration::from_secs(8 * 24 * 3600));
    mail::tell_results(ctx).await.expect("tells");
    let app = ctx.clone();
    corlith_kernel::plugin_services::prune(&app)
        .await
        .expect("prunes");

    let operator = Actor::testing_operator();
    for name in people {
        let address = format!("{name}@example.com");
        let found = export(ctx, &operator, &address).await.expect("exports");
        assert_eq!(found.messages.len(), 1, "{name}");
        assert_eq!(found.messages[0].plugin, id("courier"));
    }
    let erased = erase(ctx, &operator, "ben@example.com").await;
    assert_eq!(erased.expect("erases").messages, 1);
    let links: Vec<(String,)> = ctx
        .db
        .fetch_all(
            &corlith_db::sea_query::Query::select()
                .column("address")
                .from("plugin_links")
                .to_owned(),
        )
        .await
        .expect("reads");
    assert!(
        links.iter().all(|(link,)| !link.contains("ben")),
        "{links:?}"
    );
    post(ctx).await;
    let mut readers: Vec<String> = Vec::new();
    for email in site.sent.sent() {
        readers.extend(email.recipients().map(|to| to.address().to_owned()));
    }
    readers.sort();
    assert_eq!(readers, ["ann@example.com", "cyd@example.com"]);
    corlith_kernel::plugin_services::prune(&app)
        .await
        .expect("prunes");
}

async fn make_stories(ctx: &AppContext) {
    let story_type = Subtype::new(id("content"), id("story"), "Story").with_field(
        FieldDefinition::new(id("body"), "Body", id("formatted_text")),
    );
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), story_type)
        .await
        .expect("subtype");
}

async fn rewrite(ctx: &AppContext, item: Uuid, body: &str) {
    let raw = ctx.entities.get_raw(item).await.expect("there");
    let mut data = raw.data();
    data.fields
        .insert("body".into(), json!({ "value": body, "format": "basic" }));
    let update = ctx
        .entities
        .update(raw.id, raw.revision_id, data, RevisionMeta::default());
    corlith_kernel::text::as_site(update)
        .await
        .expect("rewritten");
}

async fn story(ctx: &AppContext, title: &str, published: bool, body: &str) -> Uuid {
    let data = EntityData::new(title)
        .published(published)
        .field("body", json!({ "value": body, "format": "basic" }));
    let new = NewEntity::new(id("content"), id("story"), data);
    let made =
        corlith_kernel::text::as_site(ctx.entities.create(new, RevisionMeta::default())).await;
    made.expect("a story").id
}

#[corlith_db::test]
async fn links_of_published_content_are_tried_and_told_of(db: Db) {
    let site = site(db, 50).await;
    let (ctx, web) = (site.app.context(), &site.web);
    make_stories(ctx).await;
    let shown = story(
        ctx,
        "Shown",
        true,
        "<p><a href=\"https://good.example.org/a#part\">a</a> \
         <a href=\"https://gone.example.org/b\">b</a> \
         <a href=\"https://moved.example.org/c\">c</a> \
         <a href=\"https://inside.example.org/d\">d</a> <a href=\"/own\">own</a></p>",
    )
    .await;
    story(
        ctx,
        "Draft",
        false,
        "<p><a href=\"https://secret.example.org/plan\">x</a></p>",
    )
    .await;
    web.say("https://good.example.org/a", 200, &[], b"");
    web.say("https://gone.example.org/b", 404, &[], b"");
    let to = [("location", "/new")];
    web.say("https://moved.example.org/c", 301, &to, b"");
    assert_eq!(links::check(ctx).await.expect("checks"), 4);
    let asked = web.asked().join("\n");
    for never in ["secret", "inside", "/new", "/own"] {
        assert!(!asked.contains(never), "{never} was asked for: {asked}");
    }
    let query = |query: Value| json!({ "do": "links", "query": query });
    let page = done(ctx, "courier", query(json!({}))).await;
    let mut found = BTreeMap::new();
    for link in page["links"].as_array().expect("links") {
        assert_eq!(link["items"][0]["id"], json!(shown));
        let address = link["address"].as_str().expect("an address").to_owned();
        found.insert(address, (link["status"].clone(), link["leads_to"].clone()));
    }
    let expected = BTreeMap::from([
        (
            "https://gone.example.org/b".to_owned(),
            (json!(404), Value::Null),
        ),
        (
            "https://good.example.org/a".to_owned(),
            (json!(200), Value::Null),
        ),
        (
            "https://inside.example.org/d".to_owned(),
            (Value::Null, Value::Null),
        ),
        (
            "https://moved.example.org/c".to_owned(),
            (json!(301), json!("https://moved.example.org/new")),
        ),
    ]);
    assert_eq!(found, expected);
    let broken = done(ctx, "courier", query(json!({ "broken": true }))).await;
    assert_eq!(broken["links"].as_array().map(Vec::len), Some(2));

    // Page by page, each once.
    let mut seen = BTreeSet::new();
    let mut asked = json!({ "limit": 1 });
    loop {
        let page = done(ctx, "courier", query(asked.clone())).await;
        seen.insert(page["links"][0]["address"].to_string());
        if page["next"].is_null() {
            break;
        }
        asked["cursor"] = page["next"].clone();
    }
    assert_eq!(seen.len(), 4);

    // Not again until its time, or until somebody asks.
    assert_eq!(links::check(ctx).await.expect("checks"), 0);
    done(ctx, "courier", json!({ "do": "recheck", "id": shown })).await;
    assert_eq!(links::check(ctx).await.expect("checks"), 4);
    site.clock
        .advance(std::time::Duration::from_secs(26 * 3600));
    assert_eq!(
        links::check(ctx).await.expect("checks"),
        2,
        "the broken ones"
    );

    // Taken back: the package hears of its links no more, even before the next reading.
    let raw = ctx.entities.get_raw(shown).await.expect("there");
    let mut data = raw.data();
    data.status = false;
    let update = ctx
        .entities
        .update(raw.id, raw.revision_id, data, RevisionMeta::default());
    corlith_kernel::text::as_site(update)
        .await
        .expect("taken back");
    let page = done(ctx, "courier", query(json!({}))).await;
    assert_eq!(page["links"], json!([]));
}

/// The token of the link in the last message to `address`.
fn token_for(site: &Site, address: &str) -> String {
    let sent = site.sent.sent();
    let to = |email: &&corlith_mail::Email| email.recipients().any(|to| to.address() == address);
    let text = sent.iter().rev().find(to).expect("a message").text.clone();
    let text = text.unwrap_or_default();
    let (_, rest) = text.split_once("/plugins/-/sender/").expect("a link");
    rest.split_whitespace().next().expect("a token").to_owned()
}

/// A package sends from the site's own address and from those an administrator added and their
/// readers confirmed, and is told which; from nothing else.
#[corlith_db::test]
async fn attack_only_a_confirmed_address_is_a_sender(db: Db) {
    let site = site(db, 50).await;
    let ctx = site.app.context();
    let own = ctx.mail.mailer().config().from.address().to_owned();
    let list = json!({ "do": "senders" });
    let from = |sender: &str| {
        let mut delivery = letter(json!({ "to": "address", "address": "ann@example.org" }));
        delivery["sender"] = json!(sender);
        deliver(delivery)
    };
    senders::add(ctx, "Sales+eu@Example.net")
        .await
        .expect("asks");
    post(ctx).await;
    let first = token_for(&site, "sales+eu@example.net");
    // Added is not confirmed, and neither is a guessed or an earlier link.
    assert_eq!(done(ctx, "courier", list.clone()).await, json!([own]));
    assert_eq!(
        refused(ctx, "courier", from("sales+eu@example.net")).await,
        "invalid"
    );
    senders::add(ctx, "sales+eu@example.net")
        .await
        .expect("asks again");
    post(ctx).await;
    for wrong in ["", "x", first.as_str()] {
        assert!(
            !senders::confirm(ctx, wrong).await.expect("answers"),
            "{wrong}"
        );
    }
    let token = token_for(&site, "sales+eu@example.net");
    assert!(senders::confirm(ctx, &token).await.expect("confirms"));
    assert!(
        !senders::confirm(ctx, &token).await.expect("answers"),
        "once"
    );
    assert!(
        senders::add(ctx, "sales+eu@example.net").await.is_err(),
        "known"
    );

    assert_eq!(
        done(ctx, "courier", list.clone()).await,
        json!([own, "sales+eu@example.net"])
    );
    done(ctx, "courier", from("sales+eu@example.net")).await;
    done(ctx, "courier", from(&own)).await;
    // A mailbox like it is another one, and so is a list or a name with an address in it.
    for forged in [
        "sales@example.net",
        "sales+us@example.net",
        "sales+eu@example.net.evil.example",
        "boss@example.net",
        "sales+eu@example.net, boss@example.net",
        "sales+eu@example.net\r\nBcc: x@example.org",
    ] {
        assert_eq!(
            refused(ctx, "courier", from(forged)).await,
            "invalid",
            "{forged}"
        );
    }
    post(ctx).await;
    let sent = site.sent.sent();
    let to_ann = sent.iter().filter(|email| {
        email
            .recipients()
            .any(|to| to.address() == "ann@example.org")
    });
    let mut senders_seen: Vec<_> = to_ann.map(|email| email.from.address()).collect();
    senders_seen.sort_unstable();
    let mut wanted = [own.as_str(), "sales+eu@example.net"];
    wanted.sort_unstable();
    assert_eq!(senders_seen, wanted);

    assert!(
        senders::remove(ctx, "SALES+eu@example.net")
            .await
            .expect("removes")
    );
    assert_eq!(done(ctx, "courier", list).await, json!([own]));
    assert_eq!(
        refused(ctx, "courier", from("sales+eu@example.net")).await,
        "invalid"
    );
}

/// A link ends after three days, and what nobody confirmed is forgotten with it.
#[corlith_db::test]
async fn attack_a_senders_link_does_not_work_for_ever(db: Db) {
    let site = site(db, 50).await;
    let ctx = site.app.context();
    senders::add(ctx, "late@example.net").await.expect("asks");
    post(ctx).await;
    let token = token_for(&site, "late@example.net");
    site.clock
        .advance(std::time::Duration::from_secs(3 * 24 * 3600 + 1));
    assert!(!senders::confirm(ctx, &token).await.expect("answers"));
    assert_eq!(senders::list(ctx).await.expect("lists").len(), 1);
    corlith_kernel::plugin_services::prune(&ctx.clone())
        .await
        .expect("prunes");
    assert!(senders::list(ctx).await.expect("lists").is_empty());
}

/// The address may be a person's.
#[corlith_db::test]
async fn a_sender_is_in_the_export_and_goes_with_the_erasure(db: Db) {
    let site = site(db, 50).await;
    let ctx = site.app.context();
    let operator = Actor::testing_operator();
    for address in ["ann@example.net", "ben@example.net"] {
        senders::add(ctx, address).await.expect("asks");
        post(ctx).await;
        let token = token_for(&site, address);
        assert!(senders::confirm(ctx, &token).await.expect("confirms"));
    }
    let found = export(ctx, &operator, "Ann@example.net")
        .await
        .expect("exports");
    let sender = found.sender.expect("a sender");
    assert!(sender.address == "ann@example.net" && sender.confirmed_at.is_some());
    let erased = erase(ctx, &operator, "Ann@example.net")
        .await
        .expect("erases");
    assert!(erased.sender);
    let left = senders::list(ctx).await.expect("lists");
    let left: Vec<_> = left.iter().map(|sender| sender.address.as_str()).collect();
    assert_eq!(left, ["ben@example.net"]);
}

/// Review 51, BB2. A message *from* a person's address is somebody else's: it was found by any
/// mention of the address in the queue, and since addresses can be senders that is every message
/// sent in their name.
#[corlith_db::test]
async fn attack_mail_to_others_is_not_the_senders_personal_data(db: Db) {
    let site = site(db, 50).await;
    let ctx = site.app.context();
    let operator = Actor::testing_operator();
    senders::add(ctx, "ann@example.net").await.expect("asks");
    post(ctx).await;
    let token = token_for(&site, "ann@example.net");
    assert!(senders::confirm(ctx, &token).await.expect("confirms"));
    let reached = |who: &str| {
        let sent = site.sent.sent();
        sent.iter()
            .any(|email| email.recipients().any(|to| to.address() == who))
    };
    let to = |who: &str| {
        let mut delivery = letter(json!({ "to": "address", "address": who }));
        delivery["sender"] = json!("ann@example.net");
        delivery["mail"]["body"][0]["text"] = json!("Ben, your test result is here");
        deliver(delivery)
    };
    // Without an erasure between, the same message arrives.
    done(ctx, "courier", to("carl@example.org")).await;
    post(ctx).await;
    assert!(reached("carl@example.org"));
    done(ctx, "courier", to("ben@example.org")).await;
    let found = export(ctx, &operator, "ann@example.net")
        .await
        .expect("exports");
    let told: Vec<_> = found.messages.iter().map(|m| m.text.clone()).collect();
    erase(ctx, &operator, "ann@example.net")
        .await
        .expect("erases");
    post(ctx).await;
    let reached = reached("ben@example.org");
    assert!(
        told.is_empty() && reached,
        "Ann's export holds {told:?}; Ben got his message: {reached}"
    );
    let sent = site.sent.sent();
    let to_ben = |email: &&corlith_mail::Email| {
        email
            .recipients()
            .any(|to| to.address() == "ben@example.org")
    };
    let email = sent.iter().find(to_ben).expect("Ben's");
    assert_eq!(
        email.from,
        ctx.mail.mailer().config().from,
        "in Ann's name no more"
    );
}

/// Review 51, BB6. The list folds every letter, the search for a person only ASCII ones.
#[corlith_db::test]
async fn a_sender_with_other_letters_is_in_the_export(db: Db) {
    let site = site(db, 50).await;
    let ctx = site.app.context();
    let operator = Actor::testing_operator();
    senders::add(ctx, "info@M\u{dc}NCHEN.example")
        .await
        .expect("asks");
    let listed = senders::list(ctx).await.expect("lists");
    assert_eq!(listed[0].address, "info@m\u{fc}nchen.example");
    let found = export(ctx, &operator, "info@M\u{dc}NCHEN.example")
        .await
        .expect("exports");
    assert!(found.sender.is_some(), "listed, and not in the export");
}

/// Review 51, second part, BB11. An erasure is to be repeated while something runs, and once a
/// message is no longer in the person's name, whatever else it says of them makes it theirs: the
/// second erasure deletes what the first one saved for its reader.
#[corlith_db::test]
async fn attack_a_second_erasure_does_not_take_the_mail_of_a_senders_readers(db: Db) {
    let site = site(db, 50).await;
    let ctx = site.app.context();
    let operator = Actor::testing_operator();
    sender_with_waiting_mail(&site).await;
    for time in ["first", "second"] {
        let erased = erase(ctx, &operator, "ann@example.net").await;
        assert_eq!(erased.expect("erases").messages, 0, "the {time} erasure");
    }
    post(ctx).await;
    assert!(reached(&site, "ben@example.org"), "Ben waits for nothing");
}

/// Review 51, second part, BB12. Only the sender's line is rewritten: the reply address and the
/// text still name the person, and the erasure says that it is complete.
#[corlith_db::test]
async fn an_erasure_tells_of_what_it_leaves_of_a_sender(db: Db) {
    let site = site(db, 50).await;
    let ctx = site.app.context();
    let operator = Actor::testing_operator();
    sender_with_waiting_mail(&site).await;
    let erased = erase(ctx, &operator, "ann@example.net").await;
    let complete = erased.expect("erases").is_complete();
    post(ctx).await;
    let sent = site.sent.sent();
    let replies = sent.iter().flat_map(|email| &email.reply_to);
    let named = replies.filter(|to| to.address() == "ann@example.net");
    assert!(named.count() == 0 || !complete, "called complete");
}

fn reached(site: &Site, who: &str) -> bool {
    let sent = site.sent.sent();
    sent.iter()
        .any(|email| email.recipients().any(|to| to.address() == who))
}

/// Ann is a sender, and a message in her name, which answers go to her for, waits for Ben.
async fn sender_with_waiting_mail(site: &Site) {
    let ctx = site.app.context();
    senders::add(ctx, "ann@example.net").await.expect("asks");
    post(ctx).await;
    let token = token_for(site, "ann@example.net");
    assert!(senders::confirm(ctx, &token).await.expect("confirms"));
    let mut delivery = letter(json!({ "to": "address", "address": "ben@example.org" }));
    delivery["sender"] = json!("ann@example.net");
    delivery["reply_to"] = json!("ann@example.net");
    done(ctx, "courier", deliver(delivery)).await;
}
