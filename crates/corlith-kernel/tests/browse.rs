//! Browsing for plugins: whom a site asks and when, what it keeps, and that nothing but the
//! listed package of a trusted publisher comes in. The other server is a map of answers that
//! records every request; no test reaches a real one.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;

use corlith_cache::ManualClock;
use corlith_core::Identifier;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_kernel::browse::{self, Here, Problem, Refused, Sort, State};
use corlith_kernel::governance::audit::{AuditQuery, audit_log};
use corlith_kernel::governance::{self, Actor, browse as decide};
use corlith_kernel::plugin_outside::Outbound;
use corlith_kernel::{App, AppBuilder, AppContext};
use corlith_plugin::catalogue::trust::Charter;
use corlith_plugin::catalogue::{
    Catalogue, Entry, Picture, Publisher, Release, SignedCatalogue, sha256,
};
use corlith_plugin::testing::example_guest;
use corlith_plugin::{HostName, OutboundRequest, OutboundResponse, Package, generate_keypair};
use ed25519_dalek::Signer;
use semver::Version;

const HOUR: Duration = Duration::from_secs(3600);
const FILE: &str = "https://plugins.example/list/index.json";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\npicture";

type Key = (ed25519_dalek::SigningKey, String);

#[derive(Debug)]
struct Web {
    answers: Mutex<BTreeMap<String, (u16, Vec<u8>)>>,
    asked: Mutex<Vec<OutboundRequest>>,
    address: Mutex<IpAddr>,
}

impl Web {
    fn say(&self, path: &str, status: u16, body: &[u8]) {
        let url = format!("https://plugins.example/list/{path}");
        let mut answers = self.answers.lock().expect("lock");
        answers.insert(url, (status, body.to_vec()));
    }

    fn silent(&self) {
        self.answers.lock().expect("lock").clear();
    }

    fn asked(&self) -> Vec<String> {
        let asked = std::mem::take(&mut *self.asked.lock().expect("lock"));
        asked.into_iter().map(|one| one.url).collect()
    }
}

#[async_trait]
impl Outbound for Web {
    async fn resolve(&self, _host: &HostName) -> corlith_core::Result<Vec<IpAddr>> {
        Ok(vec![*self.address.lock().expect("lock")])
    }

    async fn fetch(&self, request: OutboundRequest) -> corlith_core::Result<OutboundResponse> {
        let answer = self
            .answers
            .lock()
            .expect("lock")
            .get(&request.url)
            .cloned();
        let most = request.max_response_bytes;
        self.asked.lock().expect("lock").push(request);
        match answer {
            Some((status, body)) if body.len() <= most => Ok(OutboundResponse {
                status,
                headers: Vec::new(),
                body,
            }),
            _ => Err(corlith_core::Error::plugin("no answer")),
        }
    }
}

struct Site {
    app: App,
    web: Arc<Web>,
    clock: Arc<ManualClock>,
    /// Signs the catalogue, and packages.
    list: Key,
    publisher: Key,
}

impl Site {
    fn ctx(&self) -> &AppContext {
        self.app.context()
    }

    fn publish(&self, sequence: u64, plugins: Vec<Entry>) {
        self.web
            .say("index.json", 200, &self.file(sequence, plugins, &self.list));
    }

    fn file(&self, sequence: u64, plugins: Vec<Entry>, by: &Key) -> Vec<u8> {
        self.signed((0, sequence), plugins, by, None)
    }

    fn signed(
        &self,
        (charter, sequence): (u64, u64),
        plugins: Vec<Entry>,
        by: &Key,
        beside: Option<Charter>,
    ) -> Vec<u8> {
        let catalogue = Catalogue {
            format: 1,
            name: "plugins.example".into(),
            charter,
            sequence,
            issued_at: u64::try_from(chrono::Utc::now().timestamp()).expect("after 1970"),
            withdrawn_publishers: Vec::new(),
            publishers: Vec::new(),
            plugins,
        };
        let secret = std::slice::from_ref(&by.0);
        let file = SignedCatalogue::sign(&catalogue, secret, beside).expect("signs");
        file.to_bytes().expect("bytes")
    }

    /// Serve the packages and list them, newest version first.
    fn offer(&self, id: &str, packages: &[(&str, &[u8])]) -> Entry {
        let versions = packages.iter().map(|(version, package)| {
            let path = format!("files/{id}-{version}.tar.gz");
            self.web.say(&path, 200, package);
            Release {
                version: version.parse().expect("version"),
                path,
                size: package.len() as u64,
                sha256: sha256(package),
                publisher: self.publisher.1.clone(),
                interface: "0.3".into(),
                corlith: "*".parse().expect("range"),
                needs: BTreeMap::new(),
                uses: BTreeMap::new(),
                released_at: 1,
                news: Vec::new(),
                capabilities: vec!["log".into()],
                security: false,
                withdrawn: None,
            }
        });
        Entry {
            id: name(id),
            name: format!("The {id}"),
            summary: "Greets.".into(),
            author: "Example".into(),
            license: "MIT".into(),
            categories: vec!["Content".into()],
            keywords: Vec::new(),
            page: None,
            emblem: None,
            pictures: Vec::new(),
            texts: Default::default(),
            versions: versions.collect(),
        }
    }

    fn package(&self, id: &str, version: &str) -> Vec<u8> {
        package(id, version, "\"log\"", &self.publisher)
    }

    async fn open(&self) {
        decide::open(self.ctx(), &operator()).await.expect("opens");
    }

    async fn look(&self) -> Option<Problem> {
        browse::look(self.ctx()).await.expect("looks")
    }

    /// What Install says, for a refusal; the installed version otherwise.
    async fn install(&self, id: &str, version: &str) -> Result<String, String> {
        let version: Version = version.parse().expect("version");
        decide::install(self.ctx(), &operator(), &name(id), &version)
            .await
            .map(|installed| installed.version.to_string())
            .map_err(|error| error.to_string())
    }

    async fn state(&self, id: &str) -> State {
        let shelf = browse::shelf(self.ctx()).await.expect("shelf");
        let catalogue = shelf.catalogue.expect("a catalogue");
        let here = Here::now(self.ctx()).await.expect("here");
        here.state(&catalogue, catalogue.find(&name(id)).expect("listed"))
    }

    /// Grant everything it asks for.
    async fn enable(&self, id: &str) {
        let list = self.ctx().plugins.list().await.expect("lists");
        let plugin = list.iter().find(|plugin| plugin.id == name(id));
        let plugin = plugin.expect("installed");
        let granted = plugin.manifest.capabilities.iter().cloned().collect();
        let (ctx, consent) = (self.ctx(), &plugin.consent_sha256);
        governance::plugins::enable(ctx, &operator(), None, &name(id), granted, consent, &[])
            .await
            .expect("enables");
    }

    async fn has(&self, id: &str) -> bool {
        let list = self.ctx().plugins.list().await.expect("lists");
        list.iter().any(|plugin| plugin.id == name(id))
    }
}

fn name(id: &str) -> Identifier {
    Identifier::new(id).expect("id")
}

fn operator() -> Actor {
    Actor::testing_operator()
}

fn package(id: &str, version: &str, asks: &str, by: &Key) -> Vec<u8> {
    let manifest = format!(
        "id = \"{id}\"\nname = \"The {id}\"\nversion = \"{version}\"\napi_version = \"0.3\"\ncapabilities = [{asks}]\n"
    );
    let wasm = example_guest("hello").unwrap_or_else(|error| panic!("{error}"));
    let mut package = Package::new(manifest.into_bytes(), wasm).expect("a package");
    package.sign_published(&by.0, 1);
    package.to_archive().expect("packs")
}

async fn site_with(db: Db, adjust: impl FnOnce(AppBuilder, &Key) -> AppBuilder) -> Site {
    let web = Arc::new(Web {
        answers: Mutex::default(),
        asked: Mutex::default(),
        address: Mutex::new("93.184.216.34".parse().expect("an address")),
    });
    let clock = ManualClock::new(chrono::Utc::now());
    let (list, publisher) = (generate_keypair(), generate_keypair());
    let (key, trusted) = (list.1.clone(), publisher.1.clone());
    let builder = AppBuilder::testing(db)
        .outbound(Arc::clone(&web) as Arc<dyn Outbound>)
        .clock(Arc::clone(&clock) as Arc<dyn corlith_cache::Clock>)
        .settings(move |settings| {
            settings.plugins.call_timeout_ms = 60_000;
            settings.plugins.catalogue.address = FILE.into();
            settings.plugins.catalogue.keys = vec![key];
            settings.plugins.trusted_keys = vec![trusted];
        });
    let app = adjust(builder, &publisher).build().await.expect("builds");
    Site {
        app,
        web,
        clock,
        list,
        publisher,
    }
}

async fn site(db: Db) -> Site {
    site_with(db, |builder, _| builder).await
}

#[corlith_db::test]
async fn nobody_is_asked_before_an_administrator_opened_it(db: Db) {
    let site = site(db).await;
    let ctx = site.ctx();
    site.publish(1, Vec::new());
    let shelf = browse::shelf(ctx).await.expect("shelf");
    assert!(!shelf.opened && shelf.catalogue.is_none() && shelf.daily.is_none());
    assert_eq!(shelf.from, "plugins.example");
    assert!(browse::news(ctx).await.expect("news").is_empty());
    browse::look(ctx).await.expect_err("not opened");
    assert!(!browse::look_daily(ctx).await.expect("not due"));
    assert!(site.web.asked().is_empty());

    site.open().await;
    assert!(site.web.asked().is_empty(), "opening alone asks nobody");
    assert_eq!(site.look().await, None);
    assert_eq!(site.web.asked(), [FILE]);
}

#[corlith_db::test]
async fn a_request_says_nothing_of_the_site(db: Db) {
    let site = site(db).await;
    site.publish(1, Vec::new());
    site.open().await;
    site.look().await;
    site.look().await;
    let asked = std::mem::take(&mut *site.web.asked.lock().expect("lock"));
    assert_eq!(asked.len(), 2);
    for request in asked {
        let what = (request.method.as_str(), request.url.as_str());
        assert_eq!(what, ("GET", FILE));
        assert_eq!(request.headers, [("user-agent".into(), "Corlith".into())]);
        assert!(request.body.is_empty() && !request.allow_http);
    }
}

#[corlith_db::test]
async fn the_daily_look_waits_for_an_answer_and_for_a_day(db: Db) {
    let site = site(db).await;
    let ctx = site.ctx();
    site.publish(1, Vec::new());
    site.open().await;
    let due = async || browse::look_daily(ctx).await.expect("asks");
    assert!(!due().await, "not answered");
    let choose = async |daily| decide::look_daily(ctx, &operator(), daily).await;
    choose(true).await.expect("yes");
    assert!(due().await);
    assert!(!due().await, "once");
    site.clock.advance(HOUR * 23);
    assert!(!due().await);
    site.clock.advance(HOUR * 1);
    assert!(due().await);
    choose(false).await.expect("no");
    site.clock.advance(HOUR * 24 * 3);
    assert!(!due().await);
}

#[corlith_db::test]
async fn the_daily_look_can_be_ruled_out(db: Db) {
    let site = site_with(db, |builder, _| {
        builder.settings(|settings| settings.plugins.catalogue.daily_look = false)
    })
    .await;
    site.publish(1, Vec::new());
    site.open().await;
    decide::look_daily(site.ctx(), &operator(), true)
        .await
        .expect_err("the setting says no");
    assert!(!browse::look_daily(site.ctx()).await.expect("no"));
    assert!(site.web.asked().is_empty());
}

#[corlith_db::test]
async fn switched_off_there_is_nothing(db: Db) {
    let site = site_with(db, |builder, _| {
        builder.settings(|settings| settings.plugins.catalogue.enabled = false)
    })
    .await;
    let ctx = site.ctx();
    decide::open(ctx, &operator()).await.expect_err("off");
    browse::look(ctx).await.expect_err("off");
    assert!(!browse::shelf(ctx).await.expect("shelf").enabled);
    assert!(site.install("fair", "1.0.0").await.is_err());
    assert!(site.web.asked().is_empty());
}

#[corlith_db::test]
async fn a_listed_plugin_is_installed_like_an_uploaded_one_and_recorded(db: Db) {
    // The site's usual wait for upgrades: a first install does not wait.
    let site = site_with(db, |builder, _| {
        builder.settings(|settings| settings.plugins.release_age.minimum_hours = 24)
    })
    .await;
    let package = site.package("fair", "1.0.0");
    site.publish(1, vec![site.offer("fair", &[("1.0.0", &package)])]);
    site.open().await;
    site.look().await;
    let version = Version::new(1, 0, 0);
    assert_eq!(
        site.state("fair").await,
        State::Available {
            version,
            before: false
        }
    );
    site.web.asked();
    assert_eq!(site.install("fair", "1.0.0").await.as_deref(), Ok("1.0.0"));
    // Beside the list, and nowhere else on that server.
    let file = "https://plugins.example/list/files/fair-1.0.0.tar.gz";
    assert_eq!(site.web.asked(), [file]);
    let ctx = site.ctx();
    let list = ctx.plugins.list().await.expect("lists");
    let fair = &list[0];
    assert!(!fair.active && fair.granted.is_empty(), "nothing granted");
    assert!(!fair.staged && fair.candidate.is_none(), "nothing waits");
    site.enable("fair").await;
    let query = AuditQuery {
        action: Some("plugin.install".into()),
        limit: 10,
        ..AuditQuery::default()
    };
    let log = audit_log(ctx, &query).await.expect("reads");
    let from = &log.entries[0].summary["catalogue"];
    assert_eq!(from["name"], "plugins.example");
    assert_eq!(from["sequence"], 1);
}

#[corlith_db::test]
async fn another_file_in_its_place_is_not_even_opened(db: Db) {
    let site = site(db).await;
    let package = site.package("fair", "1.0.0");
    site.publish(1, vec![site.offer("fair", &[("1.0.0", &package)])]);
    site.open().await;
    site.look().await;
    let path = "files/fair-1.0.0.tar.gz";
    // Rightly signed by the trusted publisher, but not what is listed.
    let other = site.package("fair", "1.0.1");
    let mut flipped = package.clone();
    if let Some(last) = flipped.last_mut() {
        *last ^= 1;
    }
    let longer = [package.as_slice(), b"x"].concat();
    for wrong in [&other[..], &flipped, &longer, &package[..100], b""] {
        site.web.say(path, 200, wrong);
        assert!(site.install("fair", "1.0.0").await.is_err());
        assert!(!site.has("fair").await);
    }
    // A redirect is an answer like any other that is not the file.
    site.web.say(path, 302, &package);
    assert!(site.install("fair", "1.0.0").await.is_err());
    site.web.say(path, 200, &package);
    site.install("fair", "1.0.0").await.expect("the listed one");
}

#[corlith_db::test]
async fn a_signed_list_that_lies_about_a_package_brings_nothing_in(db: Db) {
    let site = site(db).await;
    site.open().await;
    let stranger = generate_keypair();
    let surveys = site.package("surveys", "1.0.0");
    let greedy = package("fair", "1.0.0", "\"log\", \"kv\"", &site.publisher);
    let foreign = package("fair", "1.0.0", "\"log\"", &stranger);
    // Another plugin under a known name; one that asks for more; another signer than named.
    for (sequence, lie) in (1..).zip([&surveys, &greedy, &foreign]) {
        site.publish(sequence, vec![site.offer("fair", &[("1.0.0", lie)])]);
        assert_eq!(site.look().await, None);
        let error = site.install("fair", "1.0.0").await.expect_err("refused");
        assert!(error.contains("not the one the list describes"), "{error}");
    }
    // Truthfully listed, a stranger's package is still a stranger's.
    let mut entry = site.offer("fair", &[("1.0.0", &foreign)]);
    entry.versions[0].publisher.clone_from(&stranger.1);
    site.publish(9, vec![entry]);
    site.look().await;
    let state = site.state("fair").await;
    assert!(matches!(state, State::Untrusted { name: None, .. }));
    assert!(site.install("fair", "1.0.0").await.is_err());
    assert!(!site.has("fair").await && !site.has("surveys").await);
}

#[corlith_db::test]
async fn only_the_version_on_offer_can_be_asked_for(db: Db) {
    let site = site(db).await;
    let (old, new) = (site.package("fair", "1.0.0"), site.package("fair", "1.1.0"));
    let mut entry = site.offer("fair", &[("1.1.0", &new), ("1.0.0", &old)]);
    site.publish(1, vec![entry.clone()]);
    site.open().await;
    site.look().await;
    site.web.asked();
    for (id, version, why) in [
        ("fair", "1.0.0", "an older one"),
        ("fair", "2.0.0", "none such"),
        ("other", "1.0.0", "not listed"),
    ] {
        assert!(site.install(id, version).await.is_err(), "{why}");
    }
    assert!(site.web.asked().is_empty(), "and nothing was fetched");
    site.install("fair", "1.1.0").await.expect("on offer");
    // It is withdrawn: whoever has it is told why, and never led back to an older one.
    entry.versions[0].withdrawn = Some("It lost entries".into());
    site.publish(2, vec![entry]);
    site.look().await;
    let news = browse::news(site.ctx()).await.expect("news");
    assert_eq!(news.withdrawn[0].withdrawn.reason, "It lost entries");
    assert!(news.updates.is_empty());
    assert!(site.install("fair", "1.0.0").await.is_err());
}

#[corlith_db::test]
async fn a_list_that_is_not_taken_leaves_the_good_one(db: Db) {
    let site = site(db).await;
    let package = site.package("fair", "1.0.0");
    let entry = site.offer("fair", &[("1.0.0", &package)]);
    site.open().await;
    site.publish(5, vec![entry.clone()]);
    assert_eq!(site.look().await, None);
    let refused = |why| Some(Problem::Refused { why });
    site.publish(4, Vec::new());
    assert_eq!(site.look().await, refused(Refused::Older));
    site.publish(5, Vec::new());
    assert_eq!(site.look().await, refused(Refused::Changed));
    // The publisher's key has no say over the list, and a stranger's has none at all.
    for key in [&generate_keypair(), &site.publisher] {
        let file = site.file(6, Vec::new(), key);
        site.web.say("index.json", 200, &file);
        assert_eq!(site.look().await, refused(Refused::NotSigned));
    }
    site.web.say("index.json", 200, b"<html>");
    assert_eq!(site.look().await, refused(Refused::Unreadable));
    let moved = site.file(7, Vec::new(), &site.list);
    site.web.say("index.json", 301, &moved);
    assert_eq!(site.look().await, Some(Problem::Unreachable));
    site.web.silent();
    assert_eq!(site.look().await, Some(Problem::Unreachable));
    let shelf = browse::shelf(site.ctx()).await.expect("shelf");
    assert_eq!(shelf.problem, Some(Problem::Unreachable));
    assert_eq!(shelf.catalogue.expect("kept").plugins, [entry]);
    site.publish(6, Vec::new());
    assert_eq!(site.look().await, None, "a newer one is taken");
}

#[corlith_db::test]
async fn an_inner_address_is_never_asked(db: Db) {
    let site = site(db).await;
    site.publish(1, Vec::new());
    site.open().await;
    for inner in ["127.0.0.1", "10.0.0.7", "169.254.169.254", "::1", "fd00::1"] {
        *site.web.address.lock().expect("lock") = inner.parse().expect("an address");
        assert_eq!(site.look().await, Some(Problem::Unreachable), "{inner}");
    }
    assert!(site.web.asked().is_empty());
}

#[corlith_db::test]
async fn a_list_nobody_renews_is_called_old_and_still_works(db: Db) {
    let site = site(db).await;
    let package = site.package("fair", "1.0.0");
    site.publish(1, vec![site.offer("fair", &[("1.0.0", &package)])]);
    site.open().await;
    site.look().await;
    let old = async || browse::shelf(site.ctx()).await.expect("shelf").old;
    site.clock.advance(HOUR * 24 * 60);
    assert!(!old().await);
    site.clock.advance(HOUR * 24 * 2);
    assert!(old().await);
    site.install("fair", "1.0.0").await.expect("still installs");
}

#[corlith_db::test]
async fn changing_the_copy_in_the_database_adds_nothing(db: Db) {
    let site = site(db.clone()).await;
    site.publish(1, Vec::new());
    site.open().await;
    site.look().await;
    let package = site.package("fair", "1.0.0");
    let entry = site.offer("fair", &[("1.0.0", &package)]);
    let forged = site.file(2, vec![entry], &generate_keypair());
    db.execute(
        &Query::update()
            .table("plugin_catalogue")
            .value("file", String::from_utf8(forged).expect("text"))
            .and_where(Expr::col("revision").gt(0))
            .to_owned(),
    )
    .await
    .expect("writes");
    let shelf = browse::shelf(site.ctx()).await.expect("shelf");
    assert!(shelf.catalogue.is_none());
    let why = Refused::NotSigned;
    assert_eq!(shelf.problem, Some(Problem::Refused { why }));
    assert!(site.install("fair", "1.0.0").await.is_err());
}

#[corlith_db::test]
async fn what_the_reserve_said_stays_said_on_this_site(db: Db) {
    let reserve = generate_keypair();
    let name = reserve.1.clone();
    let site = site_with(db, move |builder, _| {
        builder.settings(move |settings| settings.plugins.catalogue.reserve = vec![name])
    })
    .await;
    site.publish(1, Vec::new());
    site.open().await;
    site.look().await;
    let new = generate_keypair();
    let charter = Charter::sign(&reserve.0, std::slice::from_ref(&new.1), 7, 0);
    // In a file that is itself refused.
    let file = site.signed(
        (7, 1),
        Vec::new(),
        &generate_keypair(),
        Some(charter.clone()),
    );
    site.web.say("index.json", 200, &file);
    let why = Refused::NotSigned;
    assert_eq!(site.look().await, Some(Problem::Refused { why }));
    site.publish(u64::MAX, Vec::new());
    let again = site.look().await;
    assert_eq!(again, Some(Problem::Refused { why }), "the stolen key");
    let shelf = browse::shelf(site.ctx()).await.expect("shelf");
    assert!(shelf.catalogue.is_none(), "nor what it signed before");
    let file = site.signed((7, 1), Vec::new(), &new, Some(charter));
    site.web.say("index.json", 200, &file);
    assert_eq!(site.look().await, None, "the new key, whatever the number");
}

#[corlith_db::test]
async fn an_update_waits_as_the_site_decided_and_says_until_when(db: Db) {
    let site = site_with(db, |builder, _| {
        builder.settings(|settings| settings.plugins.release_age.minimum_hours = 24)
    })
    .await;
    let (old, new) = (site.package("fair", "1.0.0"), site.package("fair", "1.1.0"));
    site.open().await;
    site.publish(1, vec![site.offer("fair", &[("1.0.0", &old)])]);
    site.look().await;
    site.install("fair", "1.0.0").await.expect("installs");
    site.enable("fair").await;
    let here = State::Installed {
        installed: Version::new(1, 0, 0),
        enabled: true,
    };
    assert_eq!(site.state("fair").await, here);

    let mut entry = site.offer("fair", &[("1.1.0", &new), ("1.0.0", &old)]);
    entry.versions[0].security = true;
    site.publish(2, vec![entry]);
    site.look().await;
    let news = browse::news(site.ctx()).await.expect("news");
    assert_eq!((news.updates.len(), news.waiting.len()), (1, 0));
    assert!(news.updates[0].security);
    site.install("fair", "1.1.0").await.expect("fetched");
    let news = browse::news(site.ctx()).await.expect("news");
    assert_eq!((news.updates.len(), news.waiting.len()), (0, 1));
    assert!(news.waiting[0].security && news.waiting[0].until.is_some());
    let list = site.ctx().plugins.list().await.expect("lists");
    assert_eq!(list[0].version, Version::new(1, 0, 0), "the old one stays");
}

#[corlith_db::test]
async fn the_key_that_comes_with_corlith_counts(db: Db) {
    official_key(db, true).await;
}

#[corlith_db::test]
async fn the_key_that_comes_with_corlith_can_be_left_out(db: Db) {
    official_key(db, false).await;
}

async fn official_key(db: Db, trusted: bool) {
    let site = site_with(db, move |builder, publisher| {
        let key = publisher.1.clone();
        builder.settings(move |settings| {
            settings.plugins.trusted_keys.clear();
            settings.plugins.official.publisher_keys = vec![key];
            settings.plugins.trust_official_publisher = trusted;
        })
    })
    .await;
    let package = site.package("fair", "1.0.0");
    site.publish(1, vec![site.offer("fair", &[("1.0.0", &package)])]);
    site.open().await;
    site.look().await;
    assert_eq!(site.install("fair", "1.0.0").await.is_ok(), trusted);
    let uploaded = governance::plugins::install(site.ctx(), &operator(), &package).await;
    assert!(trusted || uploaded.is_err(), "nor as a file");
    let keys = governance::publisher_keys(site.ctx()).await.expect("keys");
    let listed = keys.iter().any(|key| key.official && key.trusted);
    assert_eq!(listed, trusted);
}

#[corlith_db::test]
async fn an_id_pinned_to_another_publisher_stays_so(db: Db) {
    let official = generate_keypair();
    let key = official.1.clone();
    let site = site_with(db, move |builder, _| {
        builder.settings(move |settings| settings.plugins.official.publisher_keys = vec![key])
    })
    .await;
    let own = site.package("fair", "1.0.0");
    governance::plugins::install(site.ctx(), &operator(), &own)
        .await
        .expect("the site's own plugin");
    let theirs = package("fair", "2.0.0", "\"log\"", &official);
    let mut entry = site.offer("fair", &[("2.0.0", &theirs)]);
    entry.versions[0].publisher.clone_from(&official.1);
    site.publish(1, vec![entry]);
    site.open().await;
    site.look().await;
    let state = site.state("fair").await;
    let other = matches!(
        state,
        State::Update {
            other_publisher: true,
            ..
        }
    );
    assert!(other, "{state:?}");
    site.install("fair", "2.0.0").await.expect("for review");
    let list = site.ctx().plugins.list().await.expect("lists");
    assert_eq!(list[0].version, Version::new(1, 0, 0));
    let waiting = list[0].candidate.as_ref().expect("staged");
    assert!(waiting.publisher_change.is_some() && waiting.soak_until.is_none());
}

#[corlith_db::test]
async fn installing_needs_the_right_and_a_fresh_proof(db: Db) {
    let site = site(db).await;
    let package = site.package("fair", "1.0.0");
    site.publish(1, vec![site.offer("fair", &[("1.0.0", &package)])]);
    site.open().await;
    site.look().await;
    site.web.asked();
    let by = corlith_auth::testing::authorized();
    let new = |who: &str| {
        let address = format!("{who}@example.com");
        corlith_auth::NewUser::new(who, address, "correct horse battery staple")
    };
    let users = &site.ctx().users;
    let nobody = users.create(&by, new("nobody")).await.expect("user");
    let version = Version::new(1, 0, 0);
    let install = async |actor: &Actor| {
        let answer = decide::install(site.ctx(), actor, &name("fair"), &version).await;
        answer.expect_err("refused");
    };
    let session = Actor::user(nobody.id);
    install(&Actor::unattended(nobody.id)).await;
    install(&session).await;
    let ctx = site.ctx();
    decide::open(ctx, &session).await.expect_err("no right");
    decide::look_daily(ctx, &session, true)
        .await
        .expect_err("no right");
    assert!(site.web.asked().is_empty(), "nothing is fetched for them");
}

#[corlith_db::test]
async fn a_picture_comes_through_the_host_once_and_only_as_listed(db: Db) {
    let site = site(db).await;
    let package = site.package("fair", "1.0.0");
    let mut entry = site.offer("fair", &[("1.0.0", &package)]);
    let svg = b"<svg onload=alert(1)>";
    let picture = |path: &str, bytes: &[u8]| Picture {
        path: path.into(),
        size: bytes.len() as u64,
        sha256: sha256(bytes),
        alt: "A fair".into(),
    };
    entry.pictures = vec![picture("a.png", PNG), picture("b.png", svg)];
    site.web.say("a.png", 200, b"\x89PNG\r\n\x1a\nanother");
    site.web.say("b.png", 200, svg);
    site.publish(1, vec![entry]);
    site.open().await;
    site.look().await;
    site.web.asked();
    let get = async |bytes: &[u8]| {
        let found = browse::picture(site.ctx(), &sha256(bytes)).await;
        found.expect("asks")
    };
    assert!(get(b"not listed").await.is_none());
    assert!(site.web.asked().is_empty());
    assert!(get(PNG).await.is_none(), "another picture in its place");
    assert!(get(svg).await.is_none(), "no picture, whatever its name");
    site.web.say("a.png", 200, PNG);
    assert_eq!(get(PNG).await, Some((PNG.to_vec(), "image/png")));
    site.web.asked();
    site.web.silent();
    assert_eq!(get(PNG).await, Some((PNG.to_vec(), "image/png")));
    assert!(site.web.asked().is_empty(), "kept");
}

#[corlith_db::test]
async fn a_folder_works_and_nothing_outside_it_is_read(db: Db) {
    let folder = tempfile::tempdir().expect("folder");
    let address = folder.path().to_str().expect("text").to_owned();
    let site = site_with(db, move |builder, _| {
        builder.settings(move |settings| settings.plugins.catalogue.address = address)
    })
    .await;
    let package = site.package("fair", "1.0.0");
    let entry = site.offer("fair", &[("1.0.0", &package)]);
    let files = folder.path().join("files");
    std::fs::create_dir(&files).expect("folder");
    let file = site.file(1, vec![entry], &site.list);
    std::fs::write(folder.path().join("index.json"), file).expect("writes");
    site.open().await;
    assert_eq!(site.look().await, None);
    let listed = files.join("fair-1.0.0.tar.gz");
    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().expect("folder");
        let secret = outside.path().join("secret");
        std::fs::write(&secret, &package).expect("writes");
        std::os::unix::fs::symlink(&secret, &listed).expect("links");
        assert!(site.install("fair", "1.0.0").await.is_err(), "a way out");
        std::fs::remove_file(&listed).expect("removes");
    }
    std::fs::write(&listed, &package).expect("writes");
    site.install("fair", "1.0.0").await.expect("installs");
    assert!(site.web.asked().is_empty());
}

#[corlith_db::test]
async fn searching_sorting_and_what_is_not_listed(db: Db) {
    let site = site(db).await;
    let package = site.package("fair", "1.0.0");
    let entry = |id: &str, title: &str, summary: &str, category: &str, at: u64| {
        let mut entry = site.offer(id, &[("1.0.0", &package)]);
        entry.name = title.into();
        entry.summary = summary.into();
        entry.categories = vec![category.into()];
        entry.versions[0].released_at = at;
        entry
    };
    site.publish(
        1,
        vec![
            entry("surveys", "Surveys", "Ask, with a form.", "Forms", 3),
            entry("forms", "Forms", "Contact and orders.", "Forms", 1),
            entry("cafe", "Café menu", "Dishes.", "Content", 2),
        ],
    );
    site.open().await;
    site.look().await;
    let shelf = browse::shelf(site.ctx()).await.expect("shelf");
    let catalogue = shelf.catalogue.expect("a catalogue");
    let find = |words: &str, category: Option<&str>, sort| -> Vec<String> {
        let found = browse::find(&catalogue, words, category, sort);
        found.iter().map(|entry| entry.id.to_string()).collect()
    };
    assert_eq!(find("", None, Sort::Best), ["cafe", "forms", "surveys"]);
    assert_eq!(find("form", None, Sort::Best), ["forms", "surveys"]);
    assert_eq!(find("CAFE", None, Sort::Best), ["cafe"]);
    assert_eq!(find("form orders", None, Sort::Best), ["forms"]);
    assert_eq!(find("", Some("Forms"), Sort::Updated), ["surveys", "forms"]);
    assert!(find("nothing", None, Sort::Best).is_empty());
    let expected = [("Content".to_owned(), 1), ("Forms".to_owned(), 2)];
    assert_eq!(browse::categories(&catalogue), expected);

    governance::plugins::install(site.ctx(), &operator(), &package)
        .await
        .expect("installs");
    let here = Here::now(site.ctx()).await.expect("here");
    let unlisted = here.unlisted(&catalogue);
    assert_eq!(unlisted.len(), 1);
    assert_eq!(unlisted[0].id, name("fair"));
}

#[corlith_db::test]
async fn an_uninstalled_plugin_is_on_offer_again_and_known(db: Db) {
    let site = site(db).await;
    let package = site.package("fair", "1.0.0");
    site.publish(1, vec![site.offer("fair", &[("1.0.0", &package)])]);
    site.open().await;
    site.look().await;
    site.install("fair", "1.0.0").await.expect("installs");
    governance::plugins::uninstall(site.ctx(), &operator(), None, &name("fair"), None)
        .await
        .expect("uninstalls");
    let version = Version::new(1, 0, 0);
    let before = true;
    assert_eq!(
        site.state("fair").await,
        State::Available { version, before }
    );
    site.install("fair", "1.0.0").await.expect("again");
}

/// Review 53, BD7.
#[corlith_db::test]
async fn a_build_without_keys_says_so_and_asks_nobody(db: Db) {
    let site = site_with(db, |builder, _| {
        builder.settings(|settings| {
            let official = corlith_core::settings::CatalogueSettings::default();
            settings.plugins.catalogue = official;
            settings.plugins.official.working.clear();
        })
    })
    .await;
    site.open().await;
    let why = Refused::NoKeys;
    assert_eq!(site.look().await, Some(Problem::Refused { why }));
    assert!(browse::shelf(site.ctx()).await.expect("shelf").no_keys);
    assert!(site.web.asked().is_empty());
}

/// The rest of the list's server may be a site with other people's uploads.
#[corlith_db::test]
async fn a_signed_list_cannot_lead_out_of_its_own_folder(db: Db) {
    let site = site(db).await;
    let package = site.package("fair", "1.0.0");
    let entry = site.offer("fair", &[("1.0.0", &package)]);
    let good = site.file(1, vec![entry], &site.list);
    site.open().await;
    let path = "files/fair-1.0.0.tar.gz";
    for elsewhere in [
        "../uploads/fair.tar.gz",
        "files/../../uploads/fair.tar.gz",
        "..%2fuploads%2ffair.tar.gz",
        "files%2ffair.tar.gz",
        "/uploads/fair.tar.gz",
        "//evil.example/fair.tar.gz",
        "https://evil.example/fair.tar.gz",
        "files/fair.tar.gz?from=uploads",
        "files/fair.tar.gz#x",
    ] {
        // Signed by the right key, by hand: the command would not make it.
        let mut file = SignedCatalogue::read(&good).expect("reads");
        file.catalogue = file.catalogue.replace(path, elsewhere);
        let message = ["corlith-plugin-catalogue-v1\0", &file.catalogue].concat();
        let signature = site.list.0.sign(message.as_bytes()).to_bytes();
        let hex = signature.iter().map(|byte| format!("{byte:02x}"));
        file.signatures[0].signature = hex.collect();
        let bytes = file.to_bytes().expect("bytes");
        site.web.say("index.json", 200, &bytes);
        let why = Refused::Unreadable;
        let refused = Some(Problem::Refused { why });
        assert_eq!(site.look().await, refused, "{elsewhere}");
        assert!(site.install("fair", "1.0.0").await.is_err());
    }
    assert!(site.web.asked().iter().all(|url| url == FILE));
}

/// Review 53, BD3. The server that has the list, without any key, takes the good list away: what
/// is kept is not what came. Bytes that are no UTF-8, in a field nobody signed or reads, grow
/// threefold on the way into the database, and then the file is too large to be read.
#[corlith_db::test]
async fn attack_a_server_without_a_key_cannot_take_the_good_list_away(db: Db) {
    let site = site(db).await;
    let package = site.package("fair", "1.0.0");
    let entry = site.offer("fair", &[("1.0.0", &package)]);
    site.publish(5, vec![entry]);
    site.open().await;
    assert_eq!(site.look().await, None);
    let served = {
        let answers = site.web.answers.lock().expect("lock");
        answers[FILE].1.clone()
    };
    let mut padded = b"{\"x\":\"".to_vec();
    padded.extend(std::iter::repeat_n(0xff, 2 * 1024 * 1024));
    padded.extend_from_slice(b"\",");
    padded.extend_from_slice(&served[1..]);
    site.web.say("index.json", 200, &padded);
    let _ = site.look().await;
    let shelf = browse::shelf(site.ctx()).await.expect("shelf");
    assert!(shelf.catalogue.is_some(), "{:?}", shelf.problem);
}

/// Review 53, BD4. The numbers a site has seen lie beside the list and are not authenticated:
/// whoever writes to the database brings back an older genuine list, withdrawn versions included.
#[corlith_db::test]
async fn attack_the_database_cannot_bring_an_older_list_back(db: Db) {
    let site = site(db.clone()).await;
    let package = site.package("fair", "1.0.0");
    let entry = site.offer("fair", &[("1.0.0", &package)]);
    let older = site.file(1, vec![entry.clone()], &site.list);
    let mut entry = entry;
    entry.versions[0].withdrawn = Some("It has a hole.".into());
    site.publish(2, vec![entry]);
    site.open().await;
    assert_eq!(site.look().await, None);
    assert!(site.install("fair", "1.0.0").await.is_err());
    db.execute(
        &Query::update()
            .table("plugin_catalogue")
            .value("file", String::from_utf8(older).expect("text"))
            .value("kept", "{}")
            .and_where(Expr::col("revision").gt(0))
            .to_owned(),
    )
    .await
    .expect("writes");
    assert!(site.install("fair", "1.0.0").await.is_err());
}

/// The list may present another publisher. That makes nobody trust their key.
#[corlith_db::test]
async fn a_plugin_of_another_publisher_is_shown_and_not_offered(db: Db) {
    let site = site(db).await;
    let ada = generate_keypair();
    let theirs = package("diary", "1.0.0", "\"log\"", &ada);
    let mut diary = site.offer("diary", &[("1.0.0", &theirs)]);
    diary.versions[0].publisher.clone_from(&ada.1);
    let own = site.package("fair", "1.0.0");
    let plugins = vec![diary, site.offer("fair", &[("1.0.0", &own)])];
    let catalogue = Catalogue {
        format: 1,
        name: "plugins.example".into(),
        charter: 0,
        sequence: 1,
        issued_at: 1,
        withdrawn_publishers: Vec::new(),
        publishers: vec![Publisher {
            name: "Ada".into(),
            keys: vec![ada.1.clone()],
            page: None,
            checked: true,
            plugins: vec![name("diary")],
        }],
        plugins,
    };
    let secret = std::slice::from_ref(&site.list.0);
    let file = SignedCatalogue::sign(&catalogue, secret, None).expect("signs");
    site.web
        .say("index.json", 200, &file.to_bytes().expect("bytes"));
    site.open().await;
    assert_eq!(site.look().await, None, "the list is taken");
    let state = site.state("diary").await;
    let named = matches!(&state, State::Untrusted { name: Some(by), .. } if by == "Ada");
    assert!(named, "{state:?}");
    site.web.asked();
    assert!(site.install("diary", "1.0.0").await.is_err());
    assert!(site.web.asked().is_empty(), "nor fetched");
    site.install("fair", "1.0.0").await.expect("the others are");
}
