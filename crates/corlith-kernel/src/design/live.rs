//! The parts of a designed page that show what the site holds: listings, menus, terms, search, the
//! way to the page, the site's name, fields of the item itself, and the pieces of packages.
//!
//! * A design stores only what was chosen ("the listing `news`, three across"). [`fill`] puts in
//!   what there is to show, at the end of [`crate::presented`]: after field access, after the
//!   `present` hooks (which hear nothing of it), and always **for the viewer of the page**. Every
//!   item, term and field goes through the same decisions as on a page of its own; who made the
//!   design is never asked.
//! * What cannot be shown — a listing that is gone, a term set without terms, a field the viewer
//!   may not see — is taken out whole. A fault takes the part out too, is logged, and keeps the
//!   page out of the cache ([`PageMedia::passing`]).
//! * What each part was made of is told to the page as cache tags ([`PageMedia::tags`]).
//! * Menus and the way to the page are in the page's `layout` already, resolved for the viewer and
//!   kept by rules of their own; their parts say only which menu and how it is drawn.
//! * An item shown among others — an entry of a listing, of the front page, of a term — shows no
//!   live parts of its own ([`among_others`]): a listing that lists the page it is on would never
//!   end, and each entry would bring all that a page may.
//! * All listings of one response show [`MAX_ENTRIES`] together and its terms are counted for
//!   [`MAX_COUNTED`]: in the order of the page, then in the zones round it ([`with_left`]), until
//!   that is used up. What is chosen twice is looked up once. A listing nothing is left for leads
//!   to its own page. One that shows more on request takes that from what all others left, and
//!   the zones are not told: a press on "More" takes nothing away elsewhere (so a response may
//!   show those entries of one listing beyond the budget, at most [`MAX_PAGE_SIZE`]).
//! * Later pages of a listing are asked for in the address, `?list=<which>.<page>`, one listing at
//!   a time ([`Asked`]). Only the page of an item itself has them ([`paged`]).

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;

use corlith_auth::Principal;
use corlith_cache::Tag;
use corlith_composition::model::{EntryPart, ListingLayout, ListingPages, Part, SiteShows};
use corlith_core::{Error, Identifier, Result};
use corlith_display::tree::{DesignedPart, LIVE_PARTS, Node, RenderTree};
use corlith_entity::{Direction, Entity, EntityQuery, SortKey, Subtype};
use corlith_listing::{MAX_PAGE_SIZE, MAX_PAGES, VisitorInput};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::pieces::{self, PieceSource, Placed};
use crate::context::AppContext;
use crate::media::PageMedia;
use crate::terms::TERM;

/// The query parameter that asks for a later page of a listing.
pub const LIST_KEY: &str = "list";
/// Most live parts one item fills in; those after them are left out (logged).
pub const MAX_LIVE: usize = 60;
/// Most entries the listings of one page show together. The designer tells of it by the same
/// number (`MOST_ENTRIES` in `frontend/src/design/problems/rules.ts`).
pub const MAX_ENTRIES: u32 = 200;
/// Most terms one page counts the items of (`MOST_COUNTED` there).
pub const MAX_COUNTED: usize = 200;
/// Under this a listing's own page is told to [`settle`]; it is not sent.
const OWN_PAGE: &str = "own_page";
/// Most terms one part shows.
const MAX_TERMS: u32 = corlith_entity::MAX_LIMIT;

/// Which page of which listing of a designed page is asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Asked {
    /// The how manieth listing of the page, from 1.
    listing: usize,
    /// From 2.
    page: u64,
}

impl Asked {
    /// `<which>.<page>`; anything that is no later page of a listing asks for nothing, so that
    /// every spelling of it is the page itself.
    pub fn parse(value: Option<&str>) -> Self {
        fn number(text: &str) -> Option<u64> {
            let digits = text.bytes().all(|byte| byte.is_ascii_digit());
            (digits && text.len() <= 3 && !text.starts_with('0')).then(|| text.parse().ok())?
        }
        value
            .and_then(|value| value.split_once('.'))
            .and_then(|(listing, page)| Some((number(listing)?, number(page)?)))
            .filter(|(listing, page)| {
                (1..=MAX_LIVE as u64).contains(listing) && (2..=MAX_PAGES).contains(page)
            })
            .and_then(|(listing, page)| {
                Some(Self {
                    listing: usize::try_from(listing).ok()?,
                    page,
                })
            })
            .unwrap_or_default()
    }

    /// The query of the page that shows this, empty for the page itself: also its cache key.
    pub fn query(self) -> String {
        if self.page == 0 {
            String::new()
        } else {
            format!("{LIST_KEY}={}.{}", self.listing, self.page)
        }
    }

    /// Whether there is such a page: `display` is what the page itself shows (its render tree).
    /// Whatever else is asked for is the page itself, so that an address cannot make a page be
    /// kept many times over.
    pub fn is_on(self, display: &Value) -> bool {
        if self.page == 0 {
            return true;
        }
        let place = Value::String(place(self.listing));
        let Some(listing) = placed_at(display, &place) else {
            return false;
        };
        let found = &listing["found"];
        let pages = found["paging"]["of"].as_u64().unwrap_or(1);
        let entries = found["items"].as_array().map_or(0, Vec::len) as u64;
        let within = listing["pages"] != json!(ListingPages::More)
            || (self.page - 1).saturating_mul(entries) < u64::from(MAX_PAGE_SIZE);
        self.page <= pages && within
    }

    fn of(self, listing: usize) -> u64 {
        if self.listing == listing {
            self.page
        } else {
            1
        }
    }
}

/// The listing of `display` that is shown at `place`.
fn placed_at<'a>(display: &'a Value, place: &Value) -> Option<&'a Value> {
    match display {
        Value::Object(map) => {
            if map.get("found").and_then(|found| found.get("place")) == Some(place) {
                return Some(display);
            }
            map.values().find_map(|value| placed_at(value, place))
        }
        Value::Array(items) => items.iter().find_map(|value| placed_at(value, place)),
        _ => None,
    }
}

tokio::task_local! {
    static ASKED: Asked;
    static INSIDE: ();
    /// What the blocks in the zones may still show together.
    static LEFT: std::sync::Mutex<Left>;
}

/// Run `work`, which shows an item as one of several: its live parts are left out.
pub async fn among_others<F: Future>(work: F) -> F::Output {
    INSIDE.scope((), work).await
}

/// Run `work`, which shows several items on one page, with `left` for the live parts of all of
/// them together.
pub(crate) async fn with_left<F: Future>(left: Left, work: F) -> F::Output {
    LEFT.scope(std::sync::Mutex::new(left), work).await
}

/// What is left on the response this is made for, all of it where nothing was said.
pub(crate) fn left_now() -> Left {
    LEFT.try_with(|left| {
        *left
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    })
    .unwrap_or_default()
}

/// Run `work`, which makes what stands round a page, with what `display` (the render tree of the
/// page itself, as sent) leaves of the budget.
pub async fn round<F: Future>(display: Option<&Value>, work: F) -> F::Output {
    with_left(Left::by(display.unwrap_or(&Value::Null)), work).await
}

/// Run `work`, the rendering of an item's own page, with the page of a listing `asked` for.
/// Outside of this a listing shows its first entries and leads to its own page for the rest.
pub async fn paged<F: Future>(asked: Asked, work: F) -> F::Output {
    ASKED.scope(asked, work).await
}

/// The item whose live parts are filled in, and who looks at it.
#[derive(Clone, Copy)]
pub(crate) struct Viewed<'a> {
    pub ctx: &'a AppContext,
    pub principal: &'a Principal,
    /// With all its values, after the `load` hooks.
    pub entity: &'a Entity,
    /// As stored: what access is decided on.
    pub decided_on: &'a Entity,
    pub subtype: &'a Subtype,
    /// The fields the viewer may see.
    pub visible: &'a BTreeSet<String>,
    /// The headings of the page, for the pieces that ask of them (`outline`).
    pub outline: &'a [Value],
}

/// What a part of kind `part.kind()` starts as in a tree: what was chosen, for [`fill`] alone.
pub(crate) fn chosen(part: &Part) -> Option<Map<String, Value>> {
    if !LIVE_PARTS.contains(&part.kind()) {
        return None;
    }
    let Ok(Value::Object(mut chosen)) = serde_json::to_value(part) else {
        return None;
    };
    for key in ["kind", "parts"] {
        chosen.remove(key);
    }
    // Where a piece stands is told to its package, if that asks what visitors do with it.
    if part.kind() != "piece" {
        chosen.remove("id");
    }
    Some(chosen)
}

/// Fill in the live parts of `tree`, whose texts are those of `fields`, or take them out; `media`
/// learns what the page then depends on.
pub(crate) fn fill<'a>(
    viewed: Viewed<'a>,
    tree: &'a mut RenderTree,
    fields: &'a Map<String, Value>,
    media: &'a mut PageMedia,
) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
    Box::pin(async move {
        let mut wanted: Vec<Wanted> = Vec::new();
        tree.retain_live(|part| {
            wanted.push((part.part.clone(), part.content.clone()));
            true
        });
        if wanted.is_empty() {
            return;
        }
        let found = if INSIDE.try_with(|()| ()).is_ok() {
            Vec::new()
        } else {
            let outline = if pieces::ask_of_headings(viewed.ctx, &placed(&wanted)).await {
                crate::presented::headings(viewed.ctx, tree, fields).await
            } else {
                Vec::new()
            };
            let viewed = Viewed {
                outline: &outline,
                ..viewed
            };
            resolve(viewed, wanted, pieces::source(), media).await
        };
        let mut found = found.into_iter();
        tree.retain_live(|part: &mut DesignedPart| match found.next().flatten() {
            Some(content) => {
                part.content = content;
                true
            }
            None => false,
        });
    })
}

/// A live part's kind and what was chosen for it.
type Wanted = (String, Map<String, Value>);

/// The pieces of packages among the first [`MAX_LIVE`] of `wanted`, in their places.
fn placed(wanted: &[Wanted]) -> Vec<Option<Placed>> {
    wanted
        .iter()
        .take(MAX_LIVE)
        .map(|(kind, chosen)| (kind == "piece").then(|| read(chosen).ok()).flatten())
        .collect()
}

/// What each of `wanted` shows, in their order.
async fn resolve(
    viewed: Viewed<'_>,
    wanted: Vec<Wanted>,
    source: &dyn PieceSource,
    media: &mut PageMedia,
) -> Vec<Option<Map<String, Value>>> {
    if wanted.len() > MAX_LIVE {
        tracing::warn!(item = %viewed.entity.id, parts = wanted.len(), "a designed page has more parts filled in by the site than are shown");
    }
    let placed = placed(&wanted);
    let mut drawn = if placed.iter().any(Option::is_some) {
        INSIDE
            .scope((), pieces::draw(viewed, source, &placed, media))
            .await
    } else {
        vec![None; placed.len()]
    };
    for ((drawn, placed), (_, chosen)) in drawn.iter_mut().zip(&placed).zip(&wanted) {
        let (Some(drawn), Some(placed)) = (drawn, placed) else {
            continue;
        };
        let id = chosen.get("id").and_then(Value::as_str).unwrap_or_default();
        let (ctx, principal) = (viewed.ctx, viewed.principal);
        let (plugin, name) = (&placed.plugin, &placed.name);
        let counted = crate::plugin_events::counted_piece(ctx, principal, plugin, name, id).await;
        drawn.extend(counted.map(|counted| ("counted".to_owned(), counted)));
    }
    let mut listings = 0;
    let mut left = left_now();
    // Listings that show more on request, with their place, and which page of which is asked for.
    let mut growing: Vec<(usize, usize, Map<String, Value>)> = Vec::new();
    let mut more_of = None;
    // What was chosen before, with what it shows.
    let mut known: BTreeMap<String, Option<Map<String, Value>>> = BTreeMap::new();
    let mut found = Vec::with_capacity(wanted.len());
    for (at, (kind, chosen)) in wanted.into_iter().enumerate() {
        if at >= MAX_LIVE {
            found.push(None);
            continue;
        }
        if kind == "listing" {
            listings += 1;
        }
        let page = ASKED
            .try_with(|asked| asked.of(listings))
            .ok()
            .filter(|_| kind == "listing");
        let grows = page.is_some() && chosen.get("pages") == Some(&json!(ListingPages::More));
        // Its first page now; what more it shows once all others have theirs.
        let page = page.map(|page| if grows { 1 } else { page });
        if grows {
            if ASKED.try_with(|asked| asked.of(listings)).unwrap_or(1) > 1 {
                more_of = Some(growing.len());
            }
            growing.push((at, listings, chosen.clone()));
        }
        let room = left.entries.min(MAX_PAGE_SIZE);
        let same = match kind.as_str() {
            // Each piece is placed by itself.
            "piece" => None,
            "listing" => Some(format!("{kind} {page:?} {room} {}", json!(chosen))),
            _ => Some(format!("{kind} {}", json!(chosen))),
        };
        if let Some(shown) = same.as_ref().and_then(|same| known.get(same)) {
            found.push(left.placed(shown.clone(), listings));
            continue;
        }
        let one = INSIDE.scope((), async {
            match kind.as_str() {
                "listing" => viewed.listing(read(&chosen)?, page, room, media).await,
                "menu" => viewed.menu(chosen, media).await,
                "terms" => viewed.terms(read(&chosen)?, &mut left, media).await,
                "search" => viewed.search(chosen).await,
                "trail" => Ok(Some(chosen)),
                "site" => viewed.site(chosen, media).await,
                "item" => viewed.item(read(&chosen)?, media).await,
                _ => Ok(drawn.get_mut(at).and_then(Option::take)),
            }
        });
        let shown = match one.await {
            Ok(shown) => shown,
            Err(error) => {
                tracing::warn!(%error, item = %viewed.entity.id, part = kind, "a part of a designed page could not be filled in; it is left out this time");
                media.passing = true;
                None
            }
        };
        if let Some(same) = same {
            known.insert(same, shown.clone());
        }
        found.push(left.placed(shown, listings));
    }
    // What was told of the first pages is all that the rest of the response hears of.
    let _ = LEFT.try_with(|all| {
        *all.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = left;
    });
    let spare = left.entries;
    if let Some((at, nth, chosen)) = more_of.and_then(|which| growing.get(which))
        && let Some(first) = found.get(*at).and_then(Option::as_ref)
    {
        let own = first["found"]["items"].as_array().map_or(0, Vec::len);
        let room = spare.saturating_add(u32::try_from(own).unwrap_or(u32::MAX));
        let page = ASKED.try_with(|asked| asked.of(*nth)).ok();
        let grown = INSIDE.scope((), async {
            viewed
                .listing(read(chosen)?, page, room.min(MAX_PAGE_SIZE), media)
                .await
        });
        match grown.await {
            Ok(grown) => found[*at] = left.placed(grown, *nth),
            Err(error) => {
                tracing::warn!(%error, item = %viewed.entity.id, "more of a listing could not be shown");
                media.passing = true;
            }
        }
    }
    for shown in found.iter_mut().flatten() {
        settle(shown, spare);
    }
    found
}

/// Take from the listing `shown` what was only told for the budget: the address of its own page.
/// Where nothing is left for it to show more from, that is where the rest is.
fn settle(shown: &mut Map<String, Value>, spare: u32) {
    let grows = shown.get("pages") == Some(&json!(ListingPages::More));
    let Some(Value::Object(found)) = shown.get_mut("found") else {
        return;
    };
    let own = found.remove(OWN_PAGE);
    if grows && spare == 0 && found.remove("paging").is_some() {
        if let Some(own) = own {
            found.insert("rest".to_owned(), own);
        }
        shown.remove("pages");
    }
}

/// What a response may still show and count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Left {
    entries: u32,
    counted: usize,
}

impl Default for Left {
    fn default() -> Self {
        Self {
            entries: MAX_ENTRIES,
            counted: MAX_COUNTED,
        }
    }
}

impl Left {
    /// What the render tree `display`, as sent, leaves.
    fn by(display: &Value) -> Self {
        fn count(value: &Value, left: &mut Left, counted: &mut BTreeSet<String>) {
            match value {
                Value::Object(map) => {
                    if let Some(found) = map
                        .get("found")
                        .filter(|found| found.get("listing").is_some())
                    {
                        let entries = found["items"].as_array().map_or(0, Vec::len);
                        let entries = u32::try_from(entries).unwrap_or(u32::MAX);
                        left.entries = left.entries.saturating_sub(entries);
                        return;
                    }
                    if map.get("part").and_then(Value::as_str) == Some("terms") {
                        let terms = &map["terms"];
                        // The same list in several places is counted once.
                        if counted.insert(terms.to_string()) {
                            left.counted = left.counted.saturating_sub(with_counts(terms));
                        }
                        return;
                    }
                    map.values().for_each(|value| count(value, left, counted));
                }
                Value::Array(values) => values.iter().for_each(|value| count(value, left, counted)),
                _ => {}
            }
        }
        fn with_counts(terms: &Value) -> usize {
            terms.as_array().into_iter().flatten().fold(0, |sum, term| {
                sum + usize::from(term.get("count").is_some()) + with_counts(&term["terms"])
            })
        }
        let mut left = Self::default();
        count(display, &mut left, &mut BTreeSet::new());
        left
    }

    /// Part of the key of what is kept and was made with this; empty for all of it.
    pub(crate) fn key(self) -> String {
        if self == Self::default() {
            String::new()
        } else {
            format!(":left{}.{}", self.entries, self.counted)
        }
    }

    /// `shown` in its place; what a listing shows, the `nth` of the page, is taken off what is
    /// left, and its pages get their addresses.
    fn placed(
        &mut self,
        mut shown: Option<Map<String, Value>>,
        nth: usize,
    ) -> Option<Map<String, Value>> {
        let found = shown.as_mut()?.get_mut("found");
        let Some(found) = found.filter(|found| found.get("listing").is_some()) else {
            return shown;
        };
        let entries = found["items"].as_array().map_or(0, Vec::len);
        self.entries = self
            .entries
            .saturating_sub(u32::try_from(entries).unwrap_or(u32::MAX));
        let place = place(nth);
        for way in ["previous", "next"] {
            if let Some(page) = found["paging"][way].as_u64() {
                found["paging"][way] = json!(format!("?{LIST_KEY}={nth}.{page}#{place}"));
            }
        }
        found["place"] = Value::String(place);
        shown
    }
}

fn read<T: DeserializeOwned>(chosen: &Map<String, Value>) -> Result<T> {
    serde_json::from_value(Value::Object(chosen.clone())).map_err(Error::internal)
}

fn entries(values: impl IntoIterator<Item = (&'static str, Value)>) -> Map<String, Value> {
    values
        .into_iter()
        .filter(|(_, value)| !value.is_null())
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

#[derive(Deserialize)]
struct Listing {
    listing: Identifier,
    limit: Option<u32>,
    layout: Option<ListingLayout>,
    across: Option<u8>,
    shows: Option<Vec<EntryPart>>,
    pages: Option<ListingPages>,
    empty: Option<String>,
}

#[derive(Deserialize)]
struct Terms {
    vocabulary: Identifier,
    #[serde(default)]
    counts: bool,
}

#[derive(Deserialize)]
struct Field {
    field: Identifier,
    level: Option<u8>,
}

impl Viewed<'_> {
    async fn listing(
        &self,
        chosen: Listing,
        // The page asked for, where the page has an address of its own.
        asked: Option<u64>,
        // How many entries the page may still show.
        room: u32,
        media: &mut PageMedia,
    ) -> Result<Option<Map<String, Value>>> {
        let Self { ctx, principal, .. } = *self;
        media.take(
            &[Tag::config(&format!(
                "{}{}",
                corlith_listing::DOCUMENT_PREFIX,
                chosen.listing
            ))?],
            false,
            false,
        );
        let listing = match crate::listings::get(ctx, chosen.listing.as_str()).await {
            Ok(listing) => listing,
            Err(Error::NotFound(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut prepared = crate::listings::prepare(ctx, &listing).await?;
        if prepared.unavailable.is_some() {
            return Ok(None);
        }
        if room == 0 {
            return self.led_to(&prepared).await;
        }
        // Later pages only where the page has an address of its own to ask for them, and not
        // while access hooks decide row by row: those are reached on the listing's own page.
        let wanted = chosen
            .limit
            .unwrap_or(listing.page_size)
            .clamp(1, MAX_PAGE_SIZE);
        // One the page has no room for is cut, and leads to its own page for the rest.
        let size = wanted.min(room);
        let pages = chosen
            .pages
            .filter(|_| asked.is_some() && !prepared.checked && size == wanted);
        let page = pages.and(asked).unwrap_or(1);
        let most = MAX_PAGE_SIZE.min(room);
        let mut input = VisitorInput::default();
        match pages {
            Some(ListingPages::More) => {
                let all = u64::from(size) * page;
                prepared.listing.page_size = u32::try_from(all).unwrap_or(u32::MAX);
                prepared.listing.page_size = prepared.listing.page_size.min(most);
            }
            _ => {
                prepared.listing.page_size = size;
                input.page = page - 1;
            }
        }
        let run = async |input: &VisitorInput| {
            let request = crate::listings::Request {
                input,
                parameter: None,
                limit: None,
                language: None,
                after: None,
            };
            crate::listings::run(ctx, principal, &prepared, &request).await
        };
        let mut results = run(&input).await?;
        if input.page > 0 && results.items.is_empty() {
            // Past the last page is the last page.
            let total = results.total.unwrap_or(0);
            input.page = crate::listings::last_page(total, size);
            results = run(&input).await?;
        }
        media.take(
            &crate::listings::tags(&listing, &results.items)?,
            false,
            false,
        );
        let mut shown = crate::listings::show(ctx, principal, &prepared, &results).await?;
        let mut trees = Vec::new();
        for (id, value) in &mut shown.trees {
            let mut tree: RenderTree =
                serde_json::from_value(value.take()).map_err(Error::internal)?;
            if let Some(shows) = &chosen.shows {
                keep_shown(&mut tree, shows);
            }
            *value = serde_json::to_value(&tree).map_err(Error::internal)?;
            trees.push((id.clone(), tree));
        }
        // Where text is to be shown and the entry's summary has none, its page's first words.
        let text = match &chosen.shows {
            Some(shows) => shows.contains(&EntryPart::Text),
            None => chosen.layout == Some(ListingLayout::Cards),
        };
        let mut words: BTreeMap<String, String> = BTreeMap::new();
        for (id, tree) in &trees {
            if !text || tree.nodes().any(|node| !matches!(node, Node::Image { .. })) {
                continue;
            }
            if let Some(item) = results.items.iter().find(|item| item.id.to_string() == *id) {
                words.insert(id.clone(), self.first_words(item, &prepared, media).await?);
            }
        }
        let trees: Vec<RenderTree> = trees.into_iter().map(|(_, tree)| tree).collect();
        if chosen.shows.is_some() {
            // Of what is not shown, not even a file's name is sent.
            let files: BTreeSet<String> = trees
                .iter()
                .flat_map(crate::display::shown_files)
                .map(|id| id.to_string())
                .collect();
            shown.media.files.retain(|id, _| files.contains(id));
        }
        let values: BTreeMap<Uuid, Map<String, Value>> = shown
            .items
            .iter()
            .map(|item| (item.id, item.fields.clone()))
            .collect();
        let (markup, mut urls) = crate::presented::finish(ctx, &trees, &values).await?;
        let (code, languages) = crate::language::translation::now(ctx).await?;
        let ids: Vec<Uuid> = shown.items.iter().map(|item| item.id).collect();
        if let Value::Object(urls) = &mut urls {
            urls.extend(
                crate::listings::addresses(
                    ctx,
                    principal,
                    listing.entity_type.as_str(),
                    &ids,
                    &code,
                )
                .await?,
            );
        }
        let shows = |part: EntryPart| chosen.shows.as_ref().is_some_and(|all| all.contains(&part));
        let dated = shows(EntryPart::Date) || chosen.layout == Some(ListingLayout::Timeline);
        let bylines = if shows(EntryPart::Author) {
            media.take(&crate::cards::tags()?, false, false);
            let owners: Vec<Uuid> = shown
                .items
                .iter()
                .filter_map(|item| item.owner_id)
                .collect();
            crate::cards::bylines(ctx, &owners).await?
        } else {
            BTreeMap::new()
        };
        let items: Vec<Value> = shown
            .items
            .iter()
            .map(|item| {
                let byline = item.owner_id.and_then(|owner| bylines.get(&owner));
                Value::Object(entries([
                    ("id", json!(item.id)),
                    ("title", json!(item.title)),
                    ("language", json!(item.language)),
                    ("datetime", json!(dated.then_some(item.created_at))),
                    ("author", json!(byline.map(|byline| &byline.name))),
                    ("author_url", json!(byline.map(|byline| &byline.url))),
                    (
                        "words",
                        json!(
                            words
                                .get(&item.id.to_string())
                                .filter(|words| !words.is_empty())
                        ),
                    ),
                ]))
            })
            .collect();
        let told = crate::listings::describe(ctx, &prepared, &code, &languages).await;
        // Their addresses are for whoever places the listing ([`Left::placed`]).
        let at = |page: u64| (page > 0).then_some(page);
        let number = results.page + 1;
        let (previous, next) = match pages {
            Some(ListingPages::Numbered) => (
                at(number - 1),
                results.more.then(|| at(number + 1)).flatten(),
            ),
            Some(ListingPages::More) => (
                None,
                (results.more && prepared.listing.page_size < most)
                    .then(|| at(page + 1))
                    .flatten(),
            ),
            None => (None, None),
        };
        // What no page here reaches is on the listing's own page, if it has one.
        let rest = if results.more && next.is_none() {
            told["path"].clone()
        } else {
            Value::Null
        };
        let own = told["path"].clone();
        let paging = (pages.is_some() && (previous.is_some() || next.is_some())).then(|| {
            Value::Object(entries([
                ("number", json!(number)),
                ("of", json!(results.pages())),
                ("previous", json!(previous)),
                ("next", json!(next)),
            ]))
        });
        media.take(&shown.media.tags, shown.media.private, shown.media.passing);
        Ok(Some(entries([
            ("layout", json!(chosen.layout)),
            ("across", json!(chosen.across)),
            ("shows", json!(chosen.shows)),
            ("pages", json!(chosen.pages.filter(|_| paging.is_some()))),
            ("empty", json!(chosen.empty)),
            (
                "found",
                Value::Object(entries([
                    (
                        "listing",
                        json!({
                            "name": told["name"],
                            "title": told["title"],
                            "show": told["show"],
                            "empty_text": told["empty_text"],
                        }),
                    ),
                    ("items", Value::Array(items)),
                    ("displays", Value::Object(shown.trees)),
                    ("markup", markup),
                    ("media", Value::Object(shown.media.files)),
                    ("urls", urls),
                    ("paging", json!(paging)),
                    ("rest", rest),
                    (OWN_PAGE, own),
                ])),
            ),
        ])))
    }

    /// A listing the page has no room for any more: what it is called and the way to its own
    /// page, or nothing if it has none.
    async fn led_to(
        &self,
        prepared: &crate::listings::Prepared,
    ) -> Result<Option<Map<String, Value>>> {
        let (code, languages) = crate::language::translation::now(self.ctx).await?;
        let told = crate::listings::describe(self.ctx, prepared, &code, &languages).await;
        if told["path"].is_null() {
            return Ok(None);
        }
        Ok(Some(entries([(
            "found",
            json!({
                "listing": {
                    "name": told["name"],
                    "title": told["title"],
                    "show": told["show"],
                    "empty_text": told["empty_text"],
                },
                "items": [],
                "displays": {},
                "markup": {},
                "media": {},
                "urls": {},
                "rest": told["path"],
            }),
        )])))
    }

    /// The menu's links are in the page's `layout`; here is only what it is called.
    async fn menu(
        &self,
        mut chosen: Map<String, Value>,
        media: &mut PageMedia,
    ) -> Result<Option<Map<String, Value>>> {
        let ctx = self.ctx;
        media.take(&[Tag::new(crate::paths::MENUS_TAG)?], false, false);
        let name = chosen.get("menu").and_then(Value::as_str).unwrap_or("");
        let Some(menu) = ctx
            .paths
            .menus()
            .await?
            .into_iter()
            .find(|menu| menu.name.as_str() == name)
        else {
            return Ok(None);
        };
        let document = corlith_paths::menu::document(name);
        let menu = ctx.config_translations.shown(&document, menu).await;
        chosen.insert("label".to_owned(), Value::String(menu.label));
        Ok(Some(chosen))
    }

    async fn terms(
        &self,
        chosen: Terms,
        left: &mut Left,
        media: &mut PageMedia,
    ) -> Result<Option<Map<String, Value>>> {
        let Self { ctx, principal, .. } = *self;
        let term = Identifier::new(TERM)?;
        let set = &chosen.vocabulary;
        media.take(
            &[
                Tag::entity_list(&term),
                Tag::config(&Subtype::config_name(&term, set))?,
            ],
            false,
            false,
        );
        match ctx.subtypes.get(&term, set).await {
            Ok(_) => {}
            Err(Error::NotFound(_)) => return Ok(None),
            Err(error) => return Err(error),
        }
        let query = EntityQuery::new(term)
            .subtype(set.clone())
            .status(true)
            .sort(SortKey::Title, Direction::Asc)
            .limit(MAX_TERMS);
        let found = ctx.entity_access.query(principal, query).await?;
        let shown = crate::language::translation::localize(ctx, principal, found.items).await?;
        let ids: Vec<Uuid> = shown.iter().map(|term| term.id).collect();
        let (code, languages) = crate::language::translation::now(ctx).await?;
        let addresses =
            crate::language::translation::addresses_for(ctx, principal, TERM, &ids, &code).await?;
        if chosen.counts {
            media.take(
                &[Tag::entity_list(&Identifier::new(crate::CONTENT)?)],
                false,
                false,
            );
        }
        // As many as each term's own page lists for this viewer.
        let counted = if chosen.counts && addresses.len() <= left.counted {
            left.counted -= addresses.len();
            Some(crate::terms::counts(ctx, principal, set, &ids).await?)
        } else {
            None
        };
        let mut told: BTreeMap<Uuid, Map<String, Value>> = BTreeMap::new();
        for term in &shown {
            let Some(path) = addresses.get(&term.id) else {
                continue;
            };
            let count = counted
                .as_ref()
                .map(|counted| counted.get(&term.id).copied().unwrap_or(0));
            told.insert(
                term.id,
                entries([
                    ("title", json!(term.title)),
                    ("href", json!(languages.localized_path(&code, path))),
                    ("count", json!(count)),
                ]),
            );
        }
        let forest = crate::terms::tree(ctx, principal, set).await?;
        let terms = arranged(forest, &mut told);
        Ok((!terms.is_empty()).then(|| entries([("terms", Value::Array(terms))])))
    }

    async fn search(&self, mut chosen: Map<String, Value>) -> Result<Option<Map<String, Value>>> {
        let (code, languages) = crate::language::translation::now(self.ctx).await?;
        chosen.insert(
            "action".to_owned(),
            Value::String(languages.localized_path(&code, crate::search::PAGE_PATH)),
        );
        Ok(Some(chosen))
    }

    async fn site(
        &self,
        mut chosen: Map<String, Value>,
        media: &mut PageMedia,
    ) -> Result<Option<Map<String, Value>>> {
        media.take(&[Tag::config(crate::context::SITE_CONFIG)?], false, false);
        let site = self.ctx.site_shown().await?;
        let shows: SiteShows = chosen
            .get("shows")
            .cloned()
            .and_then(|shows| serde_json::from_value(shows).ok())
            .unwrap_or(SiteShows::Name);
        // Beside the logo, its name: what it says, and what stands there without one.
        let text = match shows {
            SiteShows::Logo | SiteShows::Name => site.name,
            SiteShows::Slogan => site.slogan,
        };
        if text.is_empty() {
            return Ok(None);
        }
        chosen.insert("text".to_owned(), Value::String(text));
        if chosen.get("links_home") == Some(&Value::Bool(true)) {
            let (code, languages) = crate::language::translation::now(self.ctx).await?;
            let home = languages.localized_path(&code, "/");
            chosen.insert("link".to_owned(), json!({ "href": home }));
        }
        Ok(Some(chosen))
    }

    /// The first words of the page of `item`, of what this viewer is shown there: for an entry
    /// whose summary says nothing. Words of one line, such as a code or a colour, are none.
    async fn first_words(
        &self,
        item: &Entity,
        prepared: &crate::listings::Prepared,
        media: &mut PageMedia,
    ) -> Result<String> {
        let Self { ctx, principal, .. } = *self;
        let Some(subtype) = prepared
            .subtypes
            .iter()
            .find(|subtype| subtype.name == item.subtype)
        else {
            return Ok(String::new());
        };
        let page =
            crate::presented::present(ctx, principal, item, subtype, corlith_display::FULL).await?;
        media.take(&page.media.tags, page.media.private, page.media.passing);
        for name in page.tree.field_names() {
            let (Some(field), Some(value)) = (subtype.field(name), page.entity.fields.get(name))
            else {
                continue;
            };
            let words = match field.field_type.as_str() {
                corlith_composition::COMPOSITION => paragraphs(value),
                "long_text" | "formatted_text" => {
                    let fields = std::slice::from_ref(&field.name);
                    crate::search::text_of(ctx, subtype, &page.entity.fields, fields).await
                }
                _ => continue,
            };
            let words = shortened(&words);
            if !words.is_empty() {
                return Ok(words);
            }
        }
        Ok(String::new())
    }

    /// A field of the item itself, or its title, date or author where the type has no field of
    /// that name.
    async fn item(
        &self,
        chosen: Field,
        media: &mut PageMedia,
    ) -> Result<Option<Map<String, Value>>> {
        let Self { ctx, entity, .. } = *self;
        let level = ("level", json!(chosen.level));
        let name = chosen.field.as_str();
        let Some(field) = self.subtype.field(name) else {
            return Ok(match name {
                "title" => Some(entries([level, ("text", json!(entity.title))])),
                "date" => Some(entries([("datetime", json!(entity.created_at))])),
                "author" => {
                    media.take(&crate::cards::tags()?, false, false);
                    let Some(owner) = entity.owner_id else {
                        return Ok(None);
                    };
                    let bylines = crate::cards::bylines(ctx, &[owner]).await?;
                    bylines.get(&owner).map(|byline| {
                        entries([
                            ("text", json!(byline.name)),
                            ("link", json!({ "href": byline.url })),
                        ])
                    })
                }
                _ => None,
            });
        };
        // A page inside itself would never end.
        if !self.visible.contains(name)
            || field.field_type.as_str() == corlith_composition::COMPOSITION
        {
            return Ok(None);
        }
        let presented = crate::presented::one_field(self, &chosen.field).await?;
        if presented.tree.nodes().next().is_none() {
            return Ok(None);
        }
        let values = BTreeMap::from([(entity.id, presented.entity.fields)]);
        let (markup, urls) =
            crate::presented::finish(ctx, std::slice::from_ref(&presented.tree), &values).await?;
        media.take(
            &presented.media.tags,
            presented.media.private,
            presented.media.passing,
        );
        Ok(Some(entries([
            level,
            (
                "found",
                json!({
                    "display": presented.tree,
                    "markup": markup,
                    "media": presented.media.files,
                    "urls": urls,
                }),
            ),
        ])))
    }
}

/// The id of the how manieth listing's element: where a later page of it is shown from. Authors
/// cannot give it to anything (`corlith-` is reserved).
fn place(nth: usize) -> String {
    format!("corlith-list-{nth}")
}

/// The words of the paragraphs of a composition.
fn paragraphs(value: &Value) -> String {
    let Some(composition) = corlith_composition::Composition::from_value(value) else {
        return String::new();
    };
    let mut out = String::new();
    for (part, _) in composition.walk() {
        if let Part::Paragraph { text, .. } = part {
            out.extend(text.iter().map(|run| run.text.as_str()));
            out.push(' ');
        }
    }
    out
}

/// `text` on one line, cut at a word when it is longer than an entry of a listing needs.
fn shortened(text: &str) -> String {
    const MOST: usize = 180;
    let mut out = String::new();
    let mut chars = 0;
    for word in text.split_whitespace() {
        let more = word.chars().count() + usize::from(!out.is_empty());
        if chars + more > MOST {
            if out.is_empty() {
                out.extend(word.chars().take(MOST));
            }
            out.push('…');
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
        chars += more;
    }
    out
}

/// Leave in `tree` only what an entry that shows `shows` has of it.
fn keep_shown(tree: &mut RenderTree, shows: &[EntryPart]) {
    let picture = shows.contains(&EntryPart::Picture);
    let text = shows.contains(&EntryPart::Text);
    // The entry has one picture beside its text; without the text the others go.
    let mut pictures = 0;
    for field in tree.fields_mut() {
        field.values.retain(|node| match node {
            Node::Image { .. } => {
                pictures += 1;
                if pictures == 1 { picture } else { text }
            }
            _ => text,
        });
    }
    tree.prune_empty();
}

/// `told` in the order and under the parents `nodes` has them; a term whose parent is not told
/// stands in its place.
fn arranged(
    nodes: Vec<crate::terms::TreeNode>,
    told: &mut BTreeMap<Uuid, Map<String, Value>>,
) -> Vec<Value> {
    let mut out = Vec::new();
    for node in nodes {
        let below = arranged(node.children, told);
        match told.remove(&node.id) {
            Some(mut term) => {
                if !below.is_empty() {
                    term.insert("terms".to_owned(), Value::Array(below));
                }
                out.push(Value::Object(term));
            }
            None => out.extend(below),
        }
    }
    out
}

/// What the live ones of `parts` show **a visitor who is not signed in** on the page of item
/// `stored`, by part id, for the designer's canvas; `item` holds its values as they are shown.
/// Whoever designs sees here what visitors will get, not what they may see themselves. Each part
/// shows all it would by itself (the designer sees the whole page, so it says what the page has no
/// room for), so no more are filled in than one page's budget is enough for: the others are named
/// in `later`, to be asked for again.
pub async fn for_visitors(
    ctx: &AppContext,
    item: &Entity,
    stored: &Entity,
    subtype: &Subtype,
    parts: &[Part],
) -> Result<ForVisitors> {
    let visitor = crate::paths::anonymous(ctx).await?;
    let visible = ctx
        .display
        .visible_fields(&visitor, stored, subtype)
        .await?;
    let viewed = Viewed {
        ctx,
        principal: &visitor,
        entity: item,
        decided_on: stored,
        subtype,
        visible: &visible,
        outline: &[],
    };
    let mut later = Vec::new();
    let mut entries = 0;
    let mut counted = false;
    let (ids, wanted): (Vec<String>, Vec<Wanted>) = parts
        .iter()
        .filter_map(|part| {
            Some((
                part.id().to_owned(),
                (part.kind().to_owned(), chosen(part)?),
            ))
        })
        .filter(|(id, (kind, chosen)): &(String, Wanted)| {
            let room = match kind.as_str() {
                "listing" => {
                    let limit = chosen.get("limit").and_then(Value::as_u64);
                    let most = u64::from(MAX_PAGE_SIZE);
                    let next = entries + limit.map_or(most, |limit| limit.clamp(1, most));
                    let room = next <= u64::from(MAX_ENTRIES);
                    if room {
                        entries = next;
                    }
                    room
                }
                "terms" if chosen.get("counts") == Some(&Value::Bool(true)) => {
                    !std::mem::replace(&mut counted, true)
                }
                _ => true,
            };
            if !room {
                later.push(id.clone());
            }
            room
        })
        .unzip();
    let kinds: Vec<String> = wanted.iter().map(|(kind, _)| kind.clone()).collect();
    let mut media = PageMedia::default();
    // Nor what a plugin closed and the designer has a pass for. Boxed: a deep future.
    let found = crate::plugin_visitors::as_stranger(Box::pin(paged(
        Asked::default(),
        resolve(viewed, wanted, pieces::source(), &mut media),
    )))
    .await;
    let shown = ids
        .into_iter()
        .zip(kinds)
        .zip(found)
        .filter_map(|((id, kind), shown)| {
            let mut shown = shown?;
            shown.insert("part".to_owned(), Value::String(kind));
            Some((id, Value::Object(shown)))
        })
        .collect();
    Ok(ForVisitors { shown, later })
}

/// What [`for_visitors`] answers.
#[derive(Debug, Default)]
pub struct ForVisitors {
    /// By part id; one that shows nothing is in neither.
    pub shown: Map<String, Value>,
    /// The parts there was no room for this time.
    pub later: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_page_has_one_spelling_and_anything_else_is_the_page_itself() {
        for text in ["1.2", "60.9", "3.50"] {
            let asked = Asked::parse(Some(text));
            assert_eq!(asked.query(), format!("list={text}"));
        }
        for odd in [
            "", "1", ".", "1.", ".2", "1.1", "1.0", "0.2", "61.2", "1.02", "01.2", "1.-2", "1.2.3",
            "1.+2", " 1.2", "1.51", "1.1000", "a.b", "1.2e1",
        ] {
            assert_eq!(Asked::parse(Some(odd)), Asked::default(), "{odd}");
        }
        assert_eq!(Asked::parse(None).query(), "");
        let asked = Asked::parse(Some("2.3"));
        assert_eq!((asked.of(1), asked.of(2), asked.of(3)), (1, 3, 1));
    }

    #[test]
    fn a_term_whose_parent_is_not_shown_stands_in_its_place() {
        let ids: Vec<Uuid> = (0..4).map(|_| Uuid::now_v7()).collect();
        let node = |at: usize, children| crate::terms::TreeNode {
            id: ids[at],
            title: String::new(),
            published: true,
            position: 0,
            children,
        };
        let forest = vec![
            node(0, vec![node(1, vec![node(2, Vec::new())])]),
            node(3, Vec::new()),
        ];
        let mut told: BTreeMap<Uuid, Map<String, Value>> = [0, 2, 3]
            .into_iter()
            .map(|at| (ids[at], entries([("title", json!(at))])))
            .collect();
        assert_eq!(
            json!(arranged(forest, &mut told)),
            json!([{ "title": 0, "terms": [{ "title": 2 }] }, { "title": 3 }])
        );
    }

    #[test]
    fn only_live_parts_carry_what_was_chosen_and_no_id() {
        let part = |value: Value| serde_json::from_value::<Part>(value).expect("a part");
        let listing = part(json!({ "kind": "listing", "id": "l", "listing": "news", "across": 3 }));
        assert_eq!(
            chosen(&listing).map(Value::Object),
            Some(json!({ "listing": "news", "across": 3 }))
        );
        assert_eq!(chosen(&part(json!({ "kind": "spacer", "id": "s" }))), None);
    }
}
