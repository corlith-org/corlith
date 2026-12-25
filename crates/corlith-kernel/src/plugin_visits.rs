//! Page views, told to the plugins that may count them (`visits:read`, event `page.viewed`).
//!
//! * **No visitor is named.** A visit holds the page (and which item it shows, if
//!   anybody may open that), the referring site's host, the campaign of
//!   the address, the kind of device, a language and a country — never an address nor what the
//!   browser calls itself. Those two are used once, to make `visitor`: a digest of them with the
//!   day's salt, 32 random bytes.
//! * **One salt a day (UTC) for the whole site**, in `plugin_visit_salts`, so a visitor is the same
//!   whichever server answers and after a restart. It is overwritten and deleted when the day is
//!   over ([`forget_past`], each minute, and with the next day's first visit) and leaves the
//!   memory of each server then too: afterwards nobody can test a guess at an address against
//!   a digest. During the day whoever reads the database can; and a backup, a replica or a
//!   database's own log taken that day keeps the salt as long as it is kept itself.
//! * **Who is left out**: programs ([`is_program`]), anyone signed in who may open the
//!   administration, pages a browser only prepares, parts of one that is open
//!   (partial reloads, regions), the administration, the
//!   account pages and every other reserved path, and whatever was not answered with a page.
//!   Also whoever asks not to be followed ([`declines`]); their page is the same.
//! * **After the response**: a visit is noted once the answer is made and delivered with others
//!   from a task of its own, [`DELAY`] later, at most [`BATCH`] at a time. When no plugin listens
//!   nothing is noted. At most [`KEPT`] wait on each server; more are dropped and counted in the
//!   log. They wait in memory only: a server that crashes or stops loses those of its last
//!   [`DELAY`], and up to [`KEPT`] when plugins are slow to take them.

use std::collections::VecDeque;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::extract::{Query, Request};
use axum::http::header::{ACCEPT_LANGUAGE, CONTENT_TYPE, REFERER, USER_AGENT};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::Response;
use chrono::{DateTime, NaiveDate, Utc};
use corlith_core::{Error, Result};
use corlith_db::insert_ignore;
use corlith_db::schema::{Column, Migration, Step, Table, Type};
use corlith_db::sea_query::{Expr, ExprTrait, Query as Sql};
use corlith_http::headers::X_CORLITH_REGION;
use corlith_plugin::hook_policy::PAGE_VIEWED;
use corlith_plugin::services::{Campaign, Device, PageShows, Visit, Visits};
use sha2::{Digest, Sha256};

use crate::boxed::Boxed;
use crate::context::AppContext;

const DELAY: Duration = Duration::from_secs(5);
const BATCH: usize = 200;
const KEPT: usize = 10_000;
/// Longest campaign value or path kept, in characters.
const LONGEST: usize = 200;

const SALTS: &str = "plugin_visit_salts";

tokio::task_local! {
    /// What the page being answered here shows, for the visit noted after it.
    static SHOWN: Arc<Mutex<Option<PageShows>>>;
}

/// The page being answered is the own page of `shows`.
pub(crate) fn shown(shows: corlith_theme::placements::Shows<'_>) {
    // Outside a request that is counted nobody wants to know.
    let _ = SHOWN.try_with(|shown| {
        *shown.lock().unwrap_or_else(PoisonError::into_inner) = Some(PageShows {
            entity_type: shows.entity_type.to_owned(),
            id: shows.id.to_owned(),
            subtype: shows.subtype.to_owned(),
        });
    });
}

/// `shown`, if anybody may open it: what only the visitor may see is not told.
async fn open_to_all(ctx: &AppContext, shown: PageShows) -> Option<PageShows> {
    let id = uuid::Uuid::parse_str(&shown.id).ok()?;
    let seen = async {
        let anybody = ctx.access.principal_for(None).await?;
        crate::terms::may_view(ctx, &anybody, id).await
    };
    // Nor what a plugin closed and this visitor has a pass for.
    match crate::plugin_visitors::as_stranger(seen).await {
        Ok(true) => Some(shown),
        Ok(false) => None,
        Err(error) => {
            tracing::warn!(%error, "a page view is counted without its item");
            None
        }
    }
}

pub(crate) const MIGRATION: Migration = Migration::new(
    crate::plugin_services::PLUGIN_SERVICES_MODULE,
    "0007_visit_salts",
    &[Step::CreateTable(
        Table::new(SALTS)
            .columns(&[
                // `YYYY-MM-DD`: compared as text.
                Column::new("day", Type::Text { max: Some(10) }),
                Column::new("salt", Type::Text { max: Some(64) }),
            ])
            .primary_key(&["day"]),
    )],
);

/// The visits not delivered yet, and today's salt. Cheap to clone; one per application.
#[derive(Clone, Default)]
pub struct VisitLog(Arc<Mutex<Log>>);

#[derive(Default)]
struct Log {
    waiting: VecDeque<Visit>,
    dropped: u64,
    /// A delivery is on its way.
    scheduled: bool,
    salt: Option<(NaiveDate, String)>,
}

/// Never the salt.
impl std::fmt::Debug for VisitLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VisitLog")
            .field("waiting", &self.lock().waiting.len())
            .finish_non_exhaustive()
    }
}

impl VisitLog {
    fn lock(&self) -> MutexGuard<'_, Log> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The salt of `day`, if this process has read it. That of another day is forgotten.
    fn salt(&self, day: NaiveDate) -> Option<String> {
        let mut log = self.lock();
        log.salt.take_if(|(of, _)| *of != day);
        log.salt.as_ref().map(|(_, salt)| salt.clone())
    }

    /// Whether a delivery must be started.
    fn note(&self, visit: Visit) -> bool {
        let mut log = self.lock();
        if log.waiting.len() >= KEPT {
            log.dropped += 1;
        } else {
            log.waiting.push_back(visit);
        }
        !std::mem::replace(&mut log.scheduled, true)
    }

    fn take(&self) -> (Vec<Visit>, u64) {
        let mut log = self.lock();
        let count = log.waiting.len().min(BATCH);
        let batch = log.waiting.drain(..count).collect::<Vec<_>>();
        if batch.is_empty() {
            log.scheduled = false;
        }
        (batch, std::mem::take(&mut log.dropped))
    }
}

/// The day's digest of one visitor.
fn visitor(salt: &str, address: Option<IpAddr>, agent: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(salt);
    digest.update(address.map(|ip| ip.to_string()).unwrap_or_default());
    digest.update([0]);
    digest.update(agent);
    hex::encode(&digest.finalize()[..16])
}

/// The site's salt of `day`: the one stored first, whichever server made it.
async fn salt_of(ctx: &AppContext, day: NaiveDate) -> Result<String> {
    if let Some(salt) = ctx.visits.salt(day) {
        return Ok(salt);
    }
    let mut fresh = [0_u8; 32];
    rand::fill(&mut fresh);
    let insert = Sql::insert()
        .into_table(SALTS)
        .columns(["day", "salt"])
        .values([day.to_string().into(), hex::encode(fresh).into()])
        .map_err(Error::internal)?
        .on_conflict(insert_ignore(&["day"]))
        .to_owned();
    ctx.db.retry_transient(|| ctx.db.execute(&insert)).await?;
    let (salt,): (String,) = ctx
        .db
        .fetch_one(
            &Sql::select()
                .column("salt")
                .from(SALTS)
                .and_where(Expr::col("day").eq(day.to_string()))
                .to_owned(),
        )
        .await?;
    ctx.visits.lock().salt = Some((day, salt.clone()));
    forget_past(ctx).await?;
    Ok(salt)
}

/// Delete the salts of days that are over, overwritten first so the database's file does not
/// keep them in a freed page. How many.
pub async fn forget_past(ctx: &AppContext) -> Result<u64> {
    let today = ctx.clock.now().date_naive();
    let _ = ctx.visits.salt(today);
    let past = || Expr::col("day").lt(today.to_string());
    let none = Sql::update()
        .table(SALTS)
        .value("salt", "0".repeat(64))
        .and_where(past())
        .to_owned();
    if ctx.db.execute(&none).await? == 0 {
        return Ok(0);
    }
    ctx.db
        .execute(&Sql::delete().from_table(SALTS).and_where(past()).to_owned())
        .await
}

/// See [`crate::plugin_data::observe`].
pub(crate) fn observe(ctx: AppContext, request: Request, next: Next) -> Boxed<'static, Response> {
    Box::pin(observed(ctx, request, next))
}

async fn observed(ctx: AppContext, request: Request, next: Next) -> Response {
    // Nobody listens on most sites: then nothing is even looked at.
    if request.method() != Method::GET || ctx.hooks.providers(PAGE_VIEWED).is_empty() {
        return next.run(request).await;
    }
    let (parts, body) = request.into_parts();
    let seen = parts.clone();
    let shows = Arc::<Mutex<Option<PageShows>>>::default();
    let answer = next.run(Request::from_parts(parts, body));
    let response = SHOWN.scope(Arc::clone(&shows), answer).await;
    if response.status() != StatusCode::OK
        || !is_page(&response)
        || is_prepared(&seen.headers)
        || declines(&seen.headers)
        || is_program(agent(&seen.headers))
        || !is_public(&ctx, seen.uri.path())
    {
        return response;
    }
    // The principal is cached for the request; one that cannot be read is nobody's visit.
    match crate::principal::resolve(&ctx, &seen).await {
        Ok(principal) if !principal.is_admin && !principal.can("admin.access") => {}
        _ => return response,
    }
    let own = own_host(&ctx);
    let address = crate::client::request_client_ip(&ctx, &seen.extensions, &seen.headers);
    let country = crate::client::from_proxy(&ctx, &seen.extensions)
        .then(|| country(&seen.headers))
        .flatten();
    let now = ctx.clock.now();
    let salt = match salt_of(&ctx, now.date_naive()).await {
        Ok(salt) => salt,
        Err(error) => {
            tracing::warn!(%error, "a page view was not counted: the day's salt cannot be read");
            return response;
        }
    };
    let uri = seen
        .extensions
        .get::<axum::extract::OriginalUri>()
        .map_or(&seen.uri, |original| &original.0);
    let shows = shows.lock().unwrap_or_else(PoisonError::into_inner).take();
    let item = match shows {
        Some(shows) => open_to_all(&ctx, shows).await,
        None => None,
    };
    let visit = Visit {
        visitor: visitor(&salt, address, agent(&seen.headers)),
        country,
        item,
        ..describe(now, uri, &seen.headers, own.as_deref())
    };
    if ctx.visits.note(visit) {
        // Held weakly: a delivery that waits keeps no stopped application alive.
        let ctx = ctx.downgrade();
        tokio::spawn(async move {
            tokio::time::sleep(DELAY).await;
            if let Some(ctx) = ctx.upgrade() {
                deliver(&ctx).await;
            }
        });
    }
    response
}

impl AppContext {
    /// How many visits wait (tests).
    #[cfg(any(test, feature = "testing"))]
    pub fn visits_for_tests(&self) -> &VisitLog {
        &self.visits
    }
}

/// Hand every visit that waits to the plugins that listen.
pub async fn deliver(ctx: &AppContext) {
    loop {
        let (visits, dropped) = ctx.visits.take();
        if dropped > 0 {
            tracing::warn!(dropped, "page views were not counted: too many waited");
        }
        if visits.is_empty() {
            return;
        }
        match serde_json::to_value(Visits { visits }) {
            Ok(payload) => {
                ctx.hooks.dispatch(PAGE_VIEWED, &payload).await;
            }
            Err(error) => tracing::error!(%error, "page views could not be written"),
        }
    }
}

/// All a visit says besides the visitor and the country.
fn describe(now: DateTime<Utc>, uri: &Uri, headers: &HeaderMap, own: Option<&str>) -> Visit {
    Visit {
        // To the minute: the second would tell visits apart that nothing else does.
        at: now.format("%Y-%m-%dT%H:%M:00Z").to_string(),
        path: short(uri.path()).unwrap_or_else(|| "/".to_owned()),
        referrer: referrer(headers, own),
        campaign: campaign(uri),
        device: device(agent(headers)),
        language: language(headers),
        country: None,
        visitor: String::new(),
        item: None,
    }
}

fn header(headers: &HeaderMap, name: impl axum::http::header::AsHeaderName) -> &str {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
}

pub(crate) fn agent(headers: &HeaderMap) -> &str {
    header(headers, USER_AGENT)
}

/// A page, whole or as the frontend asks for the next one.
fn is_page(response: &Response) -> bool {
    header(response.headers(), CONTENT_TYPE).starts_with("text/html")
        || response.headers().contains_key("x-inertia")
}

/// A page a browser only prepares, or a part of one that is open already.
pub(crate) fn is_prepared(headers: &HeaderMap) -> bool {
    ["purpose", "sec-purpose", "x-moz"]
        .iter()
        .any(|name| header(headers, *name).contains("prefetch"))
        || headers.contains_key("x-inertia-partial-data")
        || headers.contains_key("x-inertia-partial-component")
        || headers.contains_key(X_CORLITH_REGION)
}

/// Whether the browser asks that its visitor is not followed: Global Privacy Control or the older
/// "Do Not Track". Nothing such a visitor does is counted, by any event of `visits:read`.
pub(crate) fn declines(headers: &HeaderMap) -> bool {
    ["sec-gpc", "dnt"]
        .iter()
        .flat_map(|name| headers.get_all(*name))
        .any(|value| value.as_bytes().trim_ascii() == b"1")
}

/// Whether a program asked, by its own account; one that names nothing is one.
pub(crate) fn is_program(agent: &str) -> bool {
    const SIGNS: [&str; 24] = [
        "bot",
        "crawl",
        "spider",
        "slurp",
        "preview",
        "headless",
        "lighthouse",
        "monitor",
        "facebookexternalhit",
        "embedly",
        "curl",
        "wget",
        "python",
        "httpclient",
        "http-client",
        "java/",
        "go-http",
        "ruby",
        "perl",
        "axios",
        "node-fetch",
        "feed",
        "scan",
        "phantom",
    ];
    let agent = agent.to_ascii_lowercase();
    !agent.starts_with("mozilla/") && !agent.starts_with("opera/")
        || SIGNS.iter().any(|sign| agent.contains(sign))
}

pub(crate) fn device(agent: &str) -> Device {
    let has = |sign: &str| agent.contains(sign);
    if has("iPad") || has("Tablet") || (has("Android") && !has("Mobile")) {
        Device::Tablet
    } else if has("Mobi") || has("iPhone") {
        Device::Mobile
    } else if has("Windows") || has("Macintosh") || has("X11") || has("CrOS") {
        Device::Desktop
    } else {
        Device::Other
    }
}

/// The site's pages: the front page (which no other page may take, so its path is reserved too),
/// and no reserved path, except where content without an address is shown.
pub(crate) fn is_public(ctx: &AppContext, path: &str) -> bool {
    path == "/"
        || ctx.paths.reserved().reserved_by(path).is_none()
        || item_part(ctx, path).is_some()
}

/// What follows the internal address of items of any type in `path` (`<id>` of `/content/<id>`).
fn item_part<'a>(ctx: &AppContext, path: &'a str) -> Option<&'a str> {
    let nil = uuid::Uuid::nil();
    ctx.paths.routed().iter().find_map(|routed| {
        let base = routed.internal_path(nil);
        path.strip_prefix(base.strip_suffix(&nil.to_string())?)
    })
}

/// Whether `path` is or is below the internal address of one item.
pub(crate) fn names_item(ctx: &AppContext, path: &str) -> bool {
    item_part(ctx, path)
        .and_then(|rest| rest.split('/').next())
        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
}

pub(crate) fn own_host(ctx: &AppContext) -> Option<String> {
    let base: Uri = ctx.settings.app.base_url.parse().ok()?;
    base.host().map(str::to_ascii_lowercase)
}

/// The host a visitor came from: `None` for this site, and for anything that is no web address.
pub(crate) fn referrer(headers: &HeaderMap, own: Option<&str>) -> Option<String> {
    let from: Uri = header(headers, REFERER).parse().ok()?;
    if !matches!(from.scheme_str(), Some("http" | "https")) {
        return None;
    }
    let host = from.host()?.to_ascii_lowercase();
    (Some(host.as_str()) != own).then(|| short(&host)).flatten()
}

/// The first language the browser asks for (`de` of `de-CH,de;q=0.9`).
fn language(headers: &HeaderMap) -> Option<String> {
    let first = header(headers, ACCEPT_LANGUAGE)
        .split([',', ';', '-'])
        .next()?;
    let code = first.trim().to_ascii_lowercase();
    ((2..=3).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_lowercase())).then_some(code)
}

/// The country a proxy says (`CF-IPCountry`, `X-Country-Code`): two letters.
pub(crate) fn country(headers: &HeaderMap) -> Option<String> {
    ["cf-ipcountry", "x-country-code"].iter().find_map(|name| {
        let code = header(headers, *name).trim().to_ascii_uppercase();
        // `XX`: not known; `T1`: no country.
        (code.len() == 2 && code != "XX" && code.bytes().all(|b| b.is_ascii_uppercase()))
            .then_some(code)
    })
}

pub(crate) fn campaign(uri: &Uri) -> Campaign {
    let mut campaign = Campaign::default();
    let Ok(Query(pairs)) = Query::<Vec<(String, String)>>::try_from_uri(uri) else {
        return campaign;
    };
    for (name, value) in pairs {
        let slot = match name.as_str() {
            "utm_source" => &mut campaign.source,
            "utm_medium" => &mut campaign.medium,
            "utm_campaign" => &mut campaign.name,
            "utm_term" => &mut campaign.term,
            "utm_content" => &mut campaign.content,
            _ => continue,
        };
        // An address in a link names whom it was sent to.
        if slot.is_none() && !value.contains('@') {
            *slot = short(&value);
        }
    }
    campaign
}

pub(crate) fn short(text: &str) -> Option<String> {
    let text: String = text
        .chars()
        .filter(|c| !c.is_control())
        .take(LONGEST)
        .collect();
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) Mobile/15E148";
    const LAPTOP: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Safari/605.1.15";

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        pairs
            .iter()
            .map(|(name, value)| {
                (
                    axum::http::HeaderName::from_static(name),
                    value.parse().expect("a value"),
                )
            })
            .collect()
    }

    #[test]
    fn a_visit_says_where_from_and_never_who() {
        let headers = headers(&[
            ("user-agent", PHONE),
            ("referer", "https://news.example/story?id=7&user=ann"),
            ("accept-language", "de-CH,de;q=0.9,en;q=0.8"),
        ]);
        let uri: Uri =
            "/shop?utm_source=letter&utm_campaign=May%20sale&utm_term=ann@example.com&secret=1"
                .parse()
                .expect("uri");
        let now = DateTime::from_timestamp(1_893_456_059, 0).expect("time");
        let visit = describe(now, &uri, &headers, Some("site.test"));
        assert_eq!(visit.at, "2030-01-01T00:00:00Z");
        assert_eq!(visit.path, "/shop");
        assert_eq!(visit.referrer.as_deref(), Some("news.example"));
        assert_eq!(visit.campaign.source.as_deref(), Some("letter"));
        assert_eq!(visit.campaign.name.as_deref(), Some("May sale"));
        assert_eq!(visit.campaign.term, None);
        assert_eq!(visit.device, Device::Mobile);
        assert_eq!(visit.language.as_deref(), Some("de"));
        let told = serde_json::to_string(&visit).expect("JSON");
        for secret in ["ann", "secret", "iPhone", "story"] {
            assert!(!told.contains(secret), "{told}");
        }
        assert_eq!(
            describe(now, &uri, &headers, Some("news.example")).referrer,
            None
        );
    }

    #[test]
    fn a_visitor_is_a_digest_of_the_salt_the_address_and_the_browser() {
        let ip = |last: u8| Some(IpAddr::from([192, 0, 2, last]));
        let first = visitor("one", ip(1), LAPTOP);
        assert_eq!(visitor("one", ip(1), LAPTOP), first);
        for other in [
            visitor("one", ip(2), LAPTOP),
            visitor("one", ip(1), PHONE),
            visitor("two", ip(1), LAPTOP),
        ] {
            assert_ne!(other, first);
        }
    }

    #[test]
    fn yesterdays_salt_leaves_the_memory_and_none_is_shown() {
        let log = VisitLog::default();
        let day = NaiveDate::from_ymd_opt(2030, 1, 1).expect("a day");
        log.lock().salt = Some((day, "secret".to_owned()));
        assert_eq!(log.salt(day).as_deref(), Some("secret"));
        assert!(!format!("{log:?}").contains("secret"));
        assert_eq!(log.salt(day.succ_opt().expect("a day")), None);
        assert_eq!(log.salt(day), None, "gone, not only unused");
    }

    #[test]
    fn programs_are_told_from_browsers() {
        for agent in [
            "",
            "curl/8.4",
            "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)",
            "Mozilla/5.0 (X11; Linux) HeadlessChrome/120.0",
            "facebookexternalhit/1.1",
        ] {
            assert!(is_program(agent), "{agent}");
        }
        for agent in [PHONE, LAPTOP] {
            assert!(!is_program(agent), "{agent}");
        }
        assert_eq!(device(LAPTOP), Device::Desktop);
        assert_eq!(
            device("Mozilla/5.0 (Linux; Android 14; SM-X200)"),
            Device::Tablet
        );
        assert_eq!(device("Mozilla/5.0 (PlayStation 5)"), Device::Other);
        assert!(is_prepared(&headers(&[(
            "sec-purpose",
            "prefetch;prerender"
        )])));
        assert!(is_prepared(&headers(&[("x-corlith-region", "refresh")])));
        assert!(!is_prepared(&headers(&[("x-inertia", "true")])));
        assert_eq!(
            country(&headers(&[("cf-ipcountry", "ch")])).as_deref(),
            Some("CH")
        );
        assert_eq!(country(&headers(&[("cf-ipcountry", "XX")])), None);
    }

    #[test]
    fn no_more_wait_than_there_is_room_for() {
        let log = VisitLog::default();
        assert!(log.note(Visit::default()), "the first starts a delivery");
        for _ in 0..KEPT {
            assert!(!log.note(Visit::default()));
        }
        let (batch, dropped) = log.take();
        assert_eq!((batch.len(), dropped), (BATCH, 1));
        while !log.take().0.is_empty() {}
        assert!(log.note(Visit::default()), "a new one is started");
    }
}
