//! What happens on the site's public pages, told to the plugins that may count it
//! (`visits:read`): addresses nothing answers (`page.missing`), what visitors search for
//! (`search.performed`), short links that are followed (`link.followed`) and what the site's own
//! script counts for a plugin (`[[measures]]`, `page.measured`; what visitors do with its pieces,
//! `piece.interacted`).
//!
//! * **Nothing says who.** An event has the minute, never the second; no address, no browser, no
//!   account, no digest of them. What a visitor typed is told in short: a search without what looks
//!   like a mail address, a card or a phone number, at most 100 characters
//!   ([`safe_words`]); a missing address without its query, at most [`LONGEST`] characters, and not
//!   at all where it may hold a secret or a name ([`may_be_told`]) or an item is that the visitor may
//!   not see.
//! * **Who is left out** is who [`crate::plugin_visits`] leaves out: anyone who may open the
//!   administration, whoever asks not to be followed, pages a browser only prepares, and for searches and links also programs. A
//!   program that finds nothing is told: that is how a dead link or a scan shows.
//! * **What the browser counts** ([`MEASURED`]) is the visitor's word: only a measure a running
//!   plugin declared, or a piece it has, is taken, once a message, from a page of this site, with a bounded value and a path as above.
//!   Nothing is kept in the browser, and no session is begun.
//! * **After the response**, from a task of its own, [`DELAY`] later, at most [`BATCH`] a call. When no
//!   plugin listens nothing is noted. Of one kind at most [`KEPT`] wait on each server, so a flood
//!   of one takes no room from another; more are dropped and counted in the log. They wait in memory
//!   only.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::body::to_bytes;
use axum::extract::{OriginalUri, Request, State};
use axum::http::request::Parts;
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use corlith_auth::Principal;
use corlith_core::{Error, Identifier};
use corlith_http::HttpError;
use corlith_plugin::declared::Piece;
use corlith_plugin::visitors::{
    Interaction, LinkFollowed, Measure, Measured, PageMeasured, PageMissing, PieceInteracted,
    SearchPerformed, safe_words,
};
use corlith_plugin::{Capability, Manifest};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::boxed::Boxed;
use crate::context::AppContext;
use crate::plugin_public::addresses::InUse;
use crate::plugin_visits as visits;

const DELAY: Duration = Duration::from_secs(5);
const BATCH: usize = 200;
const KEPT: usize = 2_000;
/// Longest path told, in characters.
pub const LONGEST: usize = 200;

const PAGE_MISSING: &str = "page.missing";
const SEARCH_PERFORMED: &str = "search.performed";
const LINK_FOLLOWED: &str = "link.followed";
const PAGE_MEASURED: &str = "page.measured";
const PIECE_INTERACTED: &str = "piece.interacted";
/// Where the site's script sends what it counted.
pub(crate) const MEASURED: &str = "/plugins/-/measured";
/// What it may send at once.
const MOST_MEASURED: usize = 64;
/// How often one message may say that the same was done with a piece.
const MOST_USED: u32 = 20;
const MOST_MEASURED_BYTES: usize = 8 * 1024;

/// A kind of event, and the plugin it is about if it is about one's own.
type Kind = (&'static str, Option<String>);

/// The events not delivered yet. Cheap to clone; one per application.
#[derive(Clone, Default)]
pub struct Happenings(Arc<Mutex<Log>>);

#[derive(Default)]
struct Log {
    kinds: BTreeMap<Kind, Waiting>,
    /// A delivery is on its way.
    scheduled: bool,
}

#[derive(Default)]
struct Waiting {
    /// By what it says, so what has a `count` is told once; the time comes first in it.
    events: BTreeMap<String, (Value, u32)>,
    noted: usize,
    dropped: u64,
}

impl std::fmt::Debug for Happenings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let waiting: usize = self.lock().kinds.values().map(|kind| kind.noted).sum();
        f.debug_struct("Happenings")
            .field("waiting", &waiting)
            .finish_non_exhaustive()
    }
}

impl Happenings {
    fn lock(&self) -> MutexGuard<'_, Log> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a delivery must be started.
    fn note(&self, kind: Kind, event: Value) -> bool {
        let counted = event.get("count").is_some();
        let mut log = self.lock();
        let waiting = log.kinds.entry(kind).or_default();
        let key = event.to_string();
        let known = waiting.events.contains_key(&key);
        if waiting.noted >= KEPT && !(counted && known) {
            waiting.dropped += 1;
        } else {
            // What is only counted takes no more room the second time.
            if !(counted && known) {
                waiting.noted += 1;
            }
            let (_, times) = waiting.events.entry(key).or_insert((event, 0));
            *times = times.saturating_add(1);
        }
        !std::mem::replace(&mut log.scheduled, true)
    }

    /// All that waits; when nothing does, the next one noted starts a delivery.
    fn take(&self) -> BTreeMap<Kind, Waiting> {
        let mut log = self.lock();
        let kinds = std::mem::take(&mut log.kinds);
        log.scheduled = !kinds.is_empty();
        kinds
    }
}

impl Waiting {
    fn told(self) -> Vec<Value> {
        let mut told = Vec::with_capacity(self.noted);
        for (mut event, times) in self.events.into_values() {
            if let Some(count) = event.get_mut("count") {
                *count = json!(times);
                told.push(event);
            } else {
                for _ in 0..times {
                    told.push(event.clone());
                }
            }
        }
        told
    }
}

fn listens(ctx: &AppContext, hook: &str) -> bool {
    !ctx.hooks.providers(hook).is_empty()
}

/// To the minute: the second would tell events apart that nothing else does.
fn minute(ctx: &AppContext) -> String {
    ctx.clock.now().format("%Y-%m-%dT%H:%M:00Z").to_string()
}

fn note(ctx: &AppContext, hook: &'static str, package: Option<&Identifier>, event: impl Serialize) {
    let event = match serde_json::to_value(event) {
        Ok(event) => event,
        Err(error) => {
            tracing::error!(%error, hook, "an event could not be written");
            return;
        }
    };
    if ctx
        .happenings
        .note((hook, package.map(ToString::to_string)), event)
    {
        // Held weakly: a delivery that waits keeps no stopped application alive.
        let ctx = ctx.downgrade();
        tokio::spawn(async move {
            tokio::time::sleep(DELAY).await;
            if let Some(ctx) = ctx.upgrade() {
                deliver(&ctx).await;
            }
        });
    }
}

/// Hand every event that waits to the plugins that listen.
pub async fn deliver(ctx: &AppContext) {
    loop {
        let kinds = ctx.happenings.take();
        if kinds.is_empty() {
            return;
        }
        for ((hook, package), waiting) in kinds {
            if waiting.dropped > 0 {
                let dropped = waiting.dropped;
                tracing::warn!(hook, dropped, "events were not told: too many waited");
            }
            for events in waiting.told().chunks(BATCH) {
                let mut payload = json!({ "events": events });
                if let Some(package) = &package {
                    payload["package"] = json!(package);
                }
                ctx.hooks.dispatch(hook, &payload).await;
            }
        }
    }
}

/// Whether what `principal` does is counted: who runs the site is not its visitor.
fn is_visitor(principal: &Principal) -> bool {
    !principal.is_admin && !principal.can("admin.access")
}

/// See [`crate::plugin_data::observe`].
pub(crate) async fn observe(ctx: AppContext, request: Request, next: Next) -> Response {
    if request.method() != Method::GET || !listens(&ctx, PAGE_MISSING) {
        return visits::observe(ctx, request, next).await;
    }
    let (parts, body) = request.into_parts();
    let seen = parts.clone();
    let response = visits::observe(ctx.clone(), Request::from_parts(parts, body), next).await;
    let closed = response
        .extensions()
        .get::<crate::paths::Closed>()
        .is_some();
    if response.status() == StatusCode::NOT_FOUND && !closed {
        missing(&ctx, &seen).await;
    }
    response
}

/// Whether a missing `path` may be told: not one that may name a person or open something. A
/// segment with an `@`, a long one of mixed letters and digits as links in mails have them, and a
/// long hexadecimal one are such.
fn may_be_told(path: &str) -> bool {
    let Some(decoded) = corlith_paths::canonical::decode_once(path) else {
        return false;
    };
    !decoded.contains(['@', '＠'])
        && !decoded.split(['/', '=', '&', ';', '.']).any(|part| {
            let has = |is: fn(&char) -> bool| part.chars().any(|c| is(&c));
            let mixed = has(char::is_ascii_digit)
                && has(char::is_ascii_lowercase)
                && has(char::is_ascii_uppercase);
            (part.len() >= 20 && mixed)
                || (part.len() >= 32 && part.chars().all(|c| c.is_ascii_hexdigit()))
        })
}

fn missing<'a>(ctx: &'a AppContext, seen: &'a Parts) -> Boxed<'a, ()> {
    Box::pin(tell_missing(ctx, seen))
}

async fn tell_missing(ctx: &AppContext, seen: &Parts) {
    // The site's own places are not for pages, and below a package's address may stand what only
    // that package gave out.
    let path = seen.uri.path();
    if visits::is_prepared(&seen.headers) || visits::declines(&seen.headers)
        || !visits::is_public(ctx, path) || !may_be_told(path)
        // The own address of an item: closed to this visitor, or gone, which the answer hides.
        || visits::names_item(ctx, path)
    {
        return;
    }
    match crate::plugin_public::answers_at(ctx, path).await {
        Ok(false) => {}
        Ok(true) => return,
        Err(error) => {
            tracing::warn!(%error, "a missing address was not told");
            return;
        }
    }
    match crate::principal::resolve(ctx, seen).await {
        Ok(principal) if is_visitor(&principal) => {}
        _ => return,
    }
    let asked = seen
        .extensions
        .get::<OriginalUri>()
        .map_or(&seen.uri, |original| &original.0);
    let Some(path) = visits::short(asked.path()) else {
        return;
    };
    let event = PageMissing {
        at: minute(ctx),
        path,
        referrer: visits::referrer(&seen.headers, visits::own_host(ctx).as_deref()),
        count: 1,
    };
    note(ctx, PAGE_MISSING, None, event);
}

/// A visitor searched the site for `words` and was shown page `page` (from 1) of `results` found,
/// in `language`.
pub fn searched(
    ctx: &AppContext,
    principal: &Principal,
    request: &Parts,
    words: &str,
    results: u64,
    page: u64,
    language: &str,
) {
    if !listens(ctx, SEARCH_PERFORMED)
        || !is_visitor(principal)
        || visits::is_prepared(&request.headers)
        || visits::declines(&request.headers)
        || visits::is_program(visits::agent(&request.headers))
    {
        return;
    }
    let words = safe_words(words);
    if words.is_empty() {
        return;
    }
    let event = SearchPerformed {
        at: minute(ctx),
        words,
        results: u32::try_from(results).unwrap_or(u32::MAX),
        page: u32::try_from(page).unwrap_or(u32::MAX),
        language: language.to_owned(),
    };
    note(ctx, SEARCH_PERFORMED, None, event);
}

/// A visitor followed the short link of `package` at `path` (the path the package gave it): told
/// to that package alone. For whatever answers short links, once it has decided to send the
/// visitor on.
pub fn link_followed(
    ctx: &AppContext,
    package: &Identifier,
    principal: &Principal,
    request: &Parts,
    path: &str,
) {
    let agent = visits::agent(&request.headers);
    if !listens(ctx, LINK_FOLLOWED)
        || !is_visitor(principal)
        || visits::is_prepared(&request.headers)
        || visits::declines(&request.headers)
        || visits::is_program(agent)
    {
        return;
    }
    let event = LinkFollowed {
        at: minute(ctx),
        path: path.to_owned(),
        referrer: visits::referrer(&request.headers, visits::own_host(ctx).as_deref()),
        campaign: visits::campaign(&request.uri).name,
        device: visits::device(agent),
    };
    note(ctx, LINK_FOLLOWED, Some(package), event);
}

/// A `[[measures]]` entry and whose it is, as the site's script is told of it.
#[derive(Debug, Clone, Serialize)]
pub struct DeclaredMeasure {
    pub plugin: Identifier,
    #[serde(flatten)]
    pub measure: Measure,
}

/// The measures of `manifest`, if what they find would reach the plugin.
pub(crate) fn declared(
    manifest: &Manifest,
    granted: &BTreeSet<Capability>,
) -> Vec<DeclaredMeasure> {
    let told = granted.contains(&Capability::VisitsRead)
        && manifest.hooks.iter().any(|hook| hook.name == PAGE_MEASURED);
    let measures = if told {
        manifest.measures.as_slice()
    } else {
        &[]
    };
    measures
        .iter()
        .map(|measure| DeclaredMeasure {
            plugin: manifest.id.clone(),
            measure: measure.clone(),
        })
        .collect()
}

/// What the script counts on the page at `path` (without a language's prefix), if anything.
pub(crate) async fn measures(ctx: &AppContext, principal: &Principal, path: &str) -> Option<Value> {
    if !is_visitor(principal) || !visits::is_public(ctx, path) {
        return None;
    }
    match crate::plugin_public::addresses::current(ctx).await {
        Ok(in_use) if !in_use.measures.is_empty() => Some(json!(in_use.measures)),
        Ok(_) => None,
        Err(error) => {
            tracing::warn!(%error, "nothing is measured on a page");
            None
        }
    }
}

/// Whether `manifest` is told what visitors do with its pieces.
pub(crate) fn hears_of_pieces(manifest: &Manifest, granted: &BTreeSet<Capability>) -> bool {
    let named = |hook: &str| manifest.hooks.iter().any(|known| known.name == hook);
    granted.contains(&Capability::VisitsRead) && named(PIECE_INTERACTED)
}

/// What the site's script needs to count what `principal` does with the piece `name` of `plugin`,
/// placed as `placement`. `None` where the plugin does not ask, and for whoever is no visitor.
pub(crate) async fn counted_piece(
    ctx: &AppContext,
    principal: &Principal,
    plugin: &Identifier,
    name: &Identifier,
    placement: &str,
) -> Option<Value> {
    if !is_visitor(principal) || !is_placement(placement) {
        return None;
    }
    let in_use = crate::plugin_public::addresses::current(ctx).await.ok()?;
    let asks = in_use.counted.contains(plugin);
    asks.then(|| json!({ "piece": name, "placement": placement }))
}

/// Whether `id` has the form of a placement's or of a part's inside content.
fn is_placement(id: &str) -> bool {
    let known = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
    (1..=64).contains(&id.len()) && id.bytes().all(known)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Counted {
    path: String,
    #[serde(default)]
    found: Vec<Found>,
    #[serde(default)]
    pieces: Vec<Used>,
}

/// What was done with one placed piece.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Used {
    plugin: Identifier,
    piece: String,
    placement: String,
    interaction: Interaction,
    value: u32,
}

/// Tell the owners of `pieces` what was done with them: a piece the plugin has, and only if it
/// asks.
fn used(ctx: &AppContext, in_use: &InUse, pieces: &[Used]) {
    let mut taken = Vec::new();
    for used in pieces.iter().take(MOST_MEASURED) {
        let has = |pieces: &Vec<Piece>| pieces.iter().any(|piece| piece.name == used.piece);
        if !in_use.counted.contains(&used.plugin)
            || !in_use.pieces.get(&used.plugin).is_some_and(has)
            || !is_placement(&used.placement)
        {
            continue;
        }
        let what = (&used.plugin, &used.piece, &used.placement, used.interaction);
        if taken.contains(&what) {
            continue;
        }
        taken.push(what);
        let event = PieceInteracted {
            at: minute(ctx),
            piece: used.piece.clone(),
            placement: used.placement.clone(),
            interaction: used.interaction,
            count: 1,
        };
        // Told once with how often it was noted.
        for _ in 0..used.value.min(MOST_USED) {
            note(ctx, PIECE_INTERACTED, Some(&used.plugin), &event);
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Found {
    plugin: Identifier,
    measure: String,
    value: u32,
}

/// The most one message may say of `what`.
fn most(what: Measured) -> u32 {
    match what {
        Measured::TimeOnPage => 24 * 60 * 60,
        _ => 100,
    }
}

/// `POST` [`MEASURED`]: what the site's script counted on one page. The answer is the same
/// whatever becomes of it.
pub(crate) async fn measured(
    State(ctx): State<AppContext>,
    request: Request,
) -> Result<StatusCode, HttpError> {
    let (parts, body) = request.into_parts();
    if !crate::plugin_public::may_measure(&ctx, &parts) {
        return Ok(StatusCode::TOO_MANY_REQUESTS);
    }
    let body = to_bytes(body, MOST_MEASURED_BYTES)
        .await
        .map_err(|_| Error::invalid("body", "too long"))?;
    let counted: Counted =
        serde_json::from_slice(&body).map_err(|_| Error::invalid("body", "not understood"))?;
    let principal = crate::principal::resolve(&ctx, &parts).await?;
    if !is_visitor(&principal)
        || visits::declines(&parts.headers)
        || visits::is_program(visits::agent(&parts.headers))
    {
        return Ok(StatusCode::NO_CONTENT);
    }
    if !is_page(&ctx, &counted.path).await? {
        return Ok(StatusCode::NO_CONTENT);
    }
    let in_use = crate::plugin_public::addresses::current(&ctx).await?;
    used(&ctx, &in_use, &counted.pieces);
    let Some(path) = plain(&counted.path) else {
        return Ok(StatusCode::NO_CONTENT);
    };
    let mut taken = BTreeSet::new();
    for found in counted.found.iter().take(MOST_MEASURED) {
        let known = in_use
            .measures
            .iter()
            .find(|known| known.plugin == found.plugin && known.measure.name == found.measure);
        let Some(known) = known.filter(|_| found.value > 0) else {
            continue;
        };
        if !taken.insert((&found.plugin, &found.measure)) {
            continue;
        }
        let event = PageMeasured {
            at: minute(&ctx),
            measure: found.measure.clone(),
            path: path.clone(),
            value: found.value.min(most(known.measure.what)),
        };
        note(&ctx, PAGE_MEASURED, Some(&found.plugin), event);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Whether `path`, as a browser has it, is of the site's pages in any language.
async fn is_page(ctx: &AppContext, path: &str) -> Result<bool, Error> {
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let Some(path) = corlith_paths::canonical::decode_once(path) else {
        return Ok(false);
    };
    let languages = ctx.languages.settings().await?;
    Ok(path.starts_with('/') && visits::is_public(ctx, languages.without_prefix(&path)))
}

/// `path` as it may be told, if it is the path of a page.
fn plain(path: &str) -> Option<String> {
    let path = path.split(['?', '#']).next()?;
    let own = path.starts_with('/') && !path.starts_with("//") && may_be_told(path);
    own.then(|| visits::short(path)).flatten()
}

impl AppContext {
    /// How many events wait (tests).
    #[cfg(any(test, feature = "testing"))]
    pub fn happenings_for_tests(&self) -> &Happenings {
        &self.happenings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(path: &str) -> Value {
        json!({ "at": "2030-01-01T00:00:00Z", "path": path, "count": 1 })
    }

    #[test]
    fn what_may_name_or_open_something_is_not_told() {
        for path in [
            "/old-page",
            "/shop/red-shoes-with-very-long-laces-and-a-buckle-2024",
            "/wp-login.php",
            "/content/0198c0de-7a11-7000-8000-0123456789ab",
        ] {
            assert!(may_be_told(path), "{path}");
        }
        for path in [
            "/letter/ann@example.com",
            "/letter/ann%40example.com",
            "/confirm/hT5kq0ZyV3bXw9LmN2sR8cJd",
            "/confirm/d41d8cd98f00b204e9800998ecf8427e",
            "/a/key=hT5kq0ZyV3bXw9LmN2sR8cJd",
        ] {
            assert!(!may_be_told(path), "{path}");
        }
    }

    #[test]
    fn equal_ones_are_counted_and_a_flood_takes_no_room_from_others() {
        let log = Happenings::default();
        assert!(log.note((PAGE_MISSING, None), event("/a")), "the first");
        assert!(!log.note((PAGE_MISSING, None), event("/a")));
        for at in 0..KEPT + 5 {
            log.note((PAGE_MISSING, None), event(&format!("/{at}")));
        }
        let search = json!({ "at": "x", "words": "shoes" });
        log.note((SEARCH_PERFORMED, None), search.clone());
        log.note((SEARCH_PERFORMED, None), search);
        let mut kinds = log.take();
        let missing = kinds.remove(&(PAGE_MISSING, None)).expect("kept");
        assert_eq!((missing.events.len(), missing.dropped), (KEPT, 6));
        let told = missing.told();
        assert!(
            told.iter()
                .any(|one| one["path"] == "/a" && one["count"] == 2)
        );
        let searches = kinds.remove(&(SEARCH_PERFORMED, None)).expect("kept");
        assert_eq!(searches.told().len(), 2, "each search is one");
        assert!(log.take().is_empty());
        assert!(log.note((PAGE_MISSING, None), event("/a")), "a new one");
    }
}
