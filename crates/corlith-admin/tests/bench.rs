//! What each kind of request costs: the statements it sends to the database, the bytes it answers
//! with, and how long it takes, on a site made here, the same one every time. Run by
//! `cargo xtask bench`, which holds statements and bytes against `xtask/perf/budget.toml` (a time
//! is only reported: it says something of the machine).
//!
//! Every request is measured twice, with [`FEW`] items on the site and with [`MANY`]: a page that
//! asks the database once for each row it shows sends more statements the second time.
//!
//! No interval ever ends here ([`NoInterval`]), so the count does not depend on when a request comes.
//! On a site that runs, a process asks the database once a second whether another instance changed
//! something in the caches or turned maintenance on: the request that comes then sends a statement
//! or two more than is counted here.
//!
//! `CORLITH_BENCH_TRACE="<request>, <visit>"` with `--nocapture` prints the statements of that request
//! on the large site.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use common::*;
use corlith_db::Db;
use corlith_entity::{Entity, EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::cards::{self, CardSettings, Pages};
use corlith_kernel::governance::api_tokens::{self, NewToken};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::language::{self, Direction, Language, LanguageSettings};
use corlith_kernel::{App, AppContext, EntityEdit, listings, pages, search};
use corlith_search::SearchSettings;
use serde_json::{Value, json};
use uuid::Uuid;

/// Fewer than any page shows at once.
const FEW: usize = 3;
/// More than any page shows at once.
const MANY: usize = 150;
const TERMS: usize = 12;
const AUTHORS: usize = 4;
/// How often a request is timed.
const TIMES: usize = 5;

const WORDS: [&str; 12] = [
    "harbour", "boat", "winter", "market", "bridge", "garden", "letter", "museum", "river",
    "season", "ticket", "window",
];

/// Text of `words` words: the same for the same `seed`.
fn text(seed: usize, words: usize) -> String {
    let words: Vec<&str> = (0..words)
        .map(|at| WORDS[(seed * 7 + at * 5 + at / 12) % WORDS.len()])
        .collect();
    words.join(" ")
}

/// The system's time, by which nothing asked once is ever asked again: the reading for intervals
/// stands still.
#[derive(Debug)]
struct NoInterval;

impl corlith_cache::Clock for NoInterval {
    fn now(&self) -> chrono::DateTime<chrono::Utc> {
        chrono::Utc::now()
    }

    fn monotonic(&self) -> Duration {
        Duration::ZERO
    }
}

async fn site(db: Db) -> App {
    app_with(db, |builder| {
        builder
            .database_sessions()
            .clock(std::sync::Arc::new(NoInterval))
            .settings(|settings| {
                settings.api.enabled = true;
                // Not zero, as other tests have it: that asks on every read.
                settings.cache.sync_interval_ms = 1_000;
            })
    })
    .await
}

struct Site {
    app: App,
    authors: Vec<Uuid>,
    terms: Vec<Entity>,
    /// The item the public pages and the editor are asked for: the first one made.
    item: Uuid,
    items: usize,
    token: String,
}

impl Site {
    async fn new(db: Db) -> Self {
        let app = site(db).await;
        let ctx = app.context();
        let operator = Actor::testing_operator();
        let mut authors = vec![admin(ctx).await.id];
        role(ctx, "reader", &["content.view_published"]).await;
        user(ctx, "rea", &["reader"]).await;
        for at in 0..AUTHORS {
            authors.push(user(ctx, &format!("author{at}"), &[]).await.id);
        }
        let mut settings = LanguageSettings::default();
        settings.languages.push(Language {
            code: "fr".into(),
            name: "Français".into(),
            direction: Direction::Ltr,
            enabled: true,
            prefix: None,
            domain: None,
        });
        language::save_settings(ctx, &operator, settings)
            .await
            .expect("languages");
        corlith_kernel::terms::create_set(ctx, &operator, name("topics"), "Topics", "")
            .await
            .expect("a term set");
        let topics = FieldDefinition::new(name("topics"), "Topics", name("entity_reference"))
            .cardinality(corlith_entity::Cardinality::Unlimited)
            .settings(json!({ "target_type": "term", "target_subtypes": ["topics"] }));
        ctx.entity_access
            .create_subtype(
                &operator,
                Subtype::new(name("content"), name("story"), "Story")
                    .with_field(FieldDefinition::new(
                        name("summary"),
                        "Summary",
                        name("long_text"),
                    ))
                    .with_field(FieldDefinition::new(
                        name("body"),
                        "Body",
                        name("long_text"),
                    ))
                    .with_field(topics),
            )
            .await
            .expect("a content type");
        let searched: SearchSettings = serde_json::from_value(json!({
            "fields": { "content.story": ["summary", "body"] },
        }))
        .expect("settings");
        search::save_settings(ctx, &operator, searched)
            .await
            .expect("search settings");
        let mut terms = Vec::new();
        for at in 0..TERMS {
            let term = EntityData::new(format!("Topic {at:02}")).published(true);
            let term = NewEntity::new(name("term"), name("topics"), term);
            terms.push(
                ctx.entities
                    .create(term, RevisionMeta::default())
                    .await
                    .expect("a term"),
            );
        }
        let listing = json!({
            "name": "news", "label": "News", "entity_type": "content", "subtypes": ["story"],
            "page_size": 25, "sort": [{ "by": "title" }],
            "page": { "path": "/news", "title": "News", "feed": "atom" },
        });
        let listing = serde_json::from_value(listing).expect("a listing");
        listings::save(ctx, &operator, listing, true)
            .await
            .expect("a listing");
        cards_of(ctx, &authors).await;
        let token = NewToken {
            owner: authors[0],
            name: "bench".to_owned(),
            scopes: None,
            expires_in_days: None,
        };
        let token = api_tokens::create(ctx, &operator, token)
            .await
            .expect("a token")
            .token
            .expose()
            .to_owned();
        Self {
            app,
            authors,
            terms,
            item: Uuid::nil(),
            items: 0,
            token,
        }
    }

    /// Add items until there are `count`.
    async fn grow(&mut self, count: usize) {
        let ctx = self.app.context();
        for at in self.items..count {
            let topics = [
                self.terms[at % TERMS].id,
                self.terms[(at * 5 + 1) % TERMS].id,
            ];
            let data = EntityData::new(format!("Story {at:03} {}", text(at, 3)))
                .published(true)
                .owner(Some(self.authors[at % self.authors.len()]))
                .field("summary", json!(text(at, 25)))
                .field("body", json!(text(at + 1, 300)))
                .field("topics", json!(topics));
            let item = ctx
                .entities
                .create(
                    NewEntity::new(name("content"), name("story"), data),
                    RevisionMeta::default(),
                )
                .await
                .expect("an item");
            if at == 0 {
                self.item = item.id;
            }
        }
        self.items = count;
        // The search index is written by jobs.
        InlineRunner::new(ctx.jobs.jobs().clone())
            .run_due()
            .await
            .expect("jobs ran");
    }
}

/// Every author has a public card, and items name their author.
async fn cards_of(ctx: &AppContext, authors: &[Uuid]) {
    let operator = Actor::testing_operator();
    let settings = CardSettings {
        pages: Pages::Chosen,
        bylines: true,
        ..CardSettings::default()
    };
    cards::save_settings(ctx, &operator, settings)
        .await
        .expect("card settings");
    governance::grant(
        ctx,
        &operator,
        corlith_auth::AUTHENTICATED_ROLE,
        cards::CARDS_PUBLISH_OWN,
        false,
    )
    .await
    .expect("a grant");
    let agreed = cards::Consent::offered(
        &cards::settings(ctx).await.expect("settings"),
        &cards::subtype(ctx).await.expect("the card's type"),
    );
    for (at, author) in authors.iter().enumerate() {
        let principal = ctx
            .access
            .principal_for(Some(*author))
            .await
            .expect("a principal");
        let card = EntityEdit {
            title: format!("Author {at}"),
            published: true,
            fields: serde_json::Map::new(),
        };
        let actor = Actor::unattended(*author);
        cards::save(
            ctx,
            &principal,
            &actor,
            *author,
            None,
            card,
            Some(agreed.clone()),
        )
        .await
        .expect("a card");
    }
}

/// How a request is made.
#[derive(Clone, Copy, PartialEq)]
enum Visit {
    /// By nobody known, with every cache empty.
    Cold,
    /// By nobody known, the second time.
    Cached,
    /// By an account that may only read, the second time.
    Reader,
    /// By an administrator, the second time.
    Administrator,
    /// By a program with an API token, the second time.
    Token,
}

impl Visit {
    fn name(self) -> &'static str {
        match self {
            Self::Cold => "cold",
            Self::Cached => "cached",
            Self::Reader => "reader",
            Self::Administrator => "administrator",
            Self::Token => "token",
        }
    }
}

const PUBLIC: &[Visit] = &[Visit::Cold, Visit::Cached, Visit::Reader];
const ANYONE: &[Visit] = &[Visit::Cold, Visit::Cached];
const ADMIN: &[Visit] = &[Visit::Administrator];
const PROGRAM: &[Visit] = &[Visit::Token];

/// Every kind of request, by the name the budget calls it.
fn requests(item: Uuid, term: Uuid) -> Vec<(&'static str, String, &'static [Visit])> {
    vec![
        ("front page", "/".to_owned(), PUBLIC),
        ("item", format!("/content/{item}"), PUBLIC),
        ("listing", "/news".to_owned(), PUBLIC),
        ("term", format!("/term/{term}"), PUBLIC),
        ("search", "/search?q=harbour".to_owned(), PUBLIC),
        ("feed", "/news/feed".to_owned(), ANYONE),
        ("sitemap", "/sitemap.xml".to_owned(), ANYONE),
        ("dashboard", "/admin".to_owned(), ADMIN),
        ("content list", "/admin/content/content".to_owned(), ADMIN),
        (
            "content list, searched",
            "/admin/content/content?text=harbour".to_owned(),
            ADMIN,
        ),
        (
            "editor",
            format!("/admin/content/content/{item}/edit"),
            ADMIN,
        ),
        (
            "new item",
            "/admin/content/content/new/story".to_owned(),
            ADMIN,
        ),
        (
            "revisions",
            format!("/admin/content/content/{item}/revisions"),
            ADMIN,
        ),
        ("terms", "/admin/terms/topics".to_owned(), ADMIN),
        ("people", "/admin/people".to_owned(), ADMIN),
        ("audit log", "/admin/audit".to_owned(), ADMIN),
        (
            "web API, items",
            "/api/v1/types/story/items?limit=50".to_owned(),
            PROGRAM,
        ),
        (
            "web API, item",
            format!("/api/v1/types/story/items/{item}"),
            PROGRAM,
        ),
        (
            "web API, search",
            "/api/v1/search?q=harbour".to_owned(),
            PROGRAM,
        ),
    ]
}

struct Clients {
    nobody: TestClient,
    reader: TestClient,
    administrator: TestClient,
}

struct Cost {
    queries: u64,
    bytes: usize,
    took: Duration,
}

async fn once(site: &Site, clients: &mut Clients, path: &str, visit: Visit) -> Cost {
    if visit == Visit::Cold {
        pages::clear_all(&site.app.context().cache)
            .await
            .expect("empty caches");
    }
    let began = Instant::now();
    let (response, queries): (TestResponse, u64) = corlith_db::testing::count(async {
        match visit {
            Visit::Cold | Visit::Cached => clients.nobody.get(path).await,
            Visit::Reader => clients.reader.get(path).await,
            Visit::Administrator => clients.administrator.get(path).await,
            Visit::Token => {
                let request = corlith_http::testing::get(path)
                    .header("authorization", format!("Bearer {}", site.token))
                    .body(axum::body::Body::empty())
                    .expect("a request");
                TestClient::new(site.app.router()).send(request).await
            }
        }
    })
    .await;
    let took = began.elapsed();
    assert_eq!(
        response.status,
        StatusCode::OK,
        "GET {path} ({}): {}",
        visit.name(),
        response.text()
    );
    Cost {
        queries,
        bytes: response.body.len(),
        took,
    }
}

/// What `path` costs, once everything a first request makes is made ([`Visit::Cold`] apart): the
/// most of [`TIMES`] requests, and their median time.
async fn measure(site: &Site, clients: &mut Clients, path: &str, visit: Visit) -> Cost {
    once(site, clients, path, visit).await;
    let mut costs = Vec::new();
    for _ in 0..TIMES {
        costs.push(once(site, clients, path, visit).await);
    }
    costs.sort_by_key(|cost| cost.took);
    Cost {
        queries: costs.iter().map(|cost| cost.queries).max().unwrap_or(0),
        bytes: costs.iter().map(|cost| cost.bytes).max().unwrap_or(0),
        took: costs[TIMES / 2].took,
    }
}

/// Whether the log is shown: during one request, the one `CORLITH_BENCH_TRACE` names.
static TRACING: AtomicBool = AtomicBool::new(false);

/// Standard error, for what belongs to that request: its statements, as the driver logs them.
struct Traced;

impl std::io::Write for Traced {
    fn write(&mut self, line: &[u8]) -> std::io::Result<usize> {
        if TRACING.load(Ordering::SeqCst) {
            std::io::stderr().write_all(line)?;
        }
        Ok(line.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        std::io::stderr().flush()
    }
}

#[corlith_db::test]
#[ignore = "a measurement: run by `cargo xtask bench`, which holds it against the budget"]
async fn what_requests_cost(db: Db) {
    let traced = std::env::var("CORLITH_BENCH_TRACE").ok();
    if traced.is_some() {
        tracing_subscriber::fmt()
            .with_max_level(tracing_subscriber::filter::LevelFilter::DEBUG)
            .with_writer(|| Traced)
            .with_ansi(false)
            .without_time()
            .init();
    }
    let database = format!("{:?}", db.backend()).to_lowercase();
    let mut site = Site::new(db).await;
    let mut clients = Clients {
        nobody: TestClient::new(site.app.router()),
        reader: sign_in(&site.app, "rea").await,
        administrator: login(&site.app, "root").await,
    };
    let mut few = Vec::new();
    let mut report: Vec<Value> = Vec::new();
    for count in [FEW, MANY] {
        site.grow(count).await;
        let mut at = 0;
        for (name, path, visits) in requests(site.item, site.terms[0].id) {
            for visit in visits {
                let cost = measure(&site, &mut clients, &path, *visit).await;
                if count == MANY && traced == Some(format!("{name}, {}", visit.name())) {
                    TRACING.store(true, Ordering::SeqCst);
                    once(&site, &mut clients, &path, *visit).await;
                    TRACING.store(false, Ordering::SeqCst);
                }
                if count == FEW {
                    few.push(cost.queries);
                } else {
                    report.push(json!({
                        "request": name,
                        "visit": visit.name(),
                        "queries_few": few[at],
                        "queries": cost.queries,
                        "bytes": cost.bytes,
                        "ms": cost.took.as_secs_f64() * 1000.0,
                    }));
                }
                at += 1;
            }
        }
    }
    let report = json!({ "database": database, "items": [FEW, MANY], "requests": report });
    let report = serde_json::to_string_pretty(&report).expect("a report");
    match std::env::var_os("CORLITH_BENCH_REPORT") {
        Some(file) => std::fs::write(file, report).expect("the report is written"),
        None => println!("{report}"),
    }
}
