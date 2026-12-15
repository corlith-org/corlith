//! Listings (`corlith-listing`), wired: stored, checked, routed and run for a viewer.
//!
//! * **Configuration.** `listing.<name>` documents, owned by the restricted
//!   `listings.administer`: exported and imported (each document checked alone by
//!   [`ListingSchema`], and against the bundles it covers — from the same import or the stored
//!   ones — and the site's paths by [`check_import`]), changed only through the authority gate
//!   ([`save`], [`delete`]), audited `listing.update` / `listing.delete`. A change moves the
//!   decision epoch (every gate change does), so no cached page or piece outlives it.
//! * **Every result row passes the same view decision as the item's own page**
//!   ([`run`]): the query is restricted in the database to what the viewer may list
//!   (`EntityAccess::query`: role permissions and every `restrict_query` handler), then each
//!   row goes through `translation::shown` — the full decision (`EntityAccess::allows`: the
//!   access hooks, deny wins; a translation only where its original is visible) and the version
//!   the viewer sees in the page's language. While no access hook is subscribed for the
//!   listing's bundles the database restriction *is* the decision, and `total` counts exactly
//!   the visible rows. While one is, rows are checked one by one (at most [`MAX_SCANNED`] per
//!   request) and no total is given: a count of the database's rows could include items a hook
//!   hides.
//! * **Field access** ([`prepare`]): a listing never selects, sorts or counts on a field a
//!   viewer could be refused (`display::field_access_hooked`, eleventh review B3) — which
//!   items match, in which order and how many would reveal the hidden values. A definition
//!   whose own criteria, sort or parameter use such a field does not run (it shows nothing);
//!   visitor filters and sorts on such a field are withdrawn (not offered; the web API refuses
//!   them). Each result is then shown with the viewer's field access like every item.
//! * **Paths** ([`route`]): a listing's page path is resolved by the router's fallback before
//!   aliases (the path is checked against aliases, redirects, reserved prefixes and other
//!   listings when saved), and re-dispatched to `/listing/<name>`, `/listing/<name>/<value>`
//!   (the address parameter) or `/listing/<name>/feed`.
//! * **Feeds** ([`feed`]) are built for a visitor who is not signed in, whoever asks: they
//!   expose only what anonymous visitors may view, and only titles, addresses and times.

use std::collections::{BTreeMap, BTreeSet};

use chrono::Utc;
use corlith_auth::Principal;
use corlith_cache::{Computed, Tag};
use corlith_core::{Error, MachineName, Permission, Result, ValidationErrors};
use corlith_display::{Component, LabelPlacement, Presentation};
use corlith_entity::{Bundle, ConfigSchema, Entity, EntityQuery};
use corlith_listing::{
    AddressParameter, Context, DOCUMENT_PREFIX, Feed, FieldMap, Layout, Listing, MAX_LISTINGS,
    MAX_PAGE_SIZE, MAX_PAGES, Show, VisitorInput,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::access::Operation;
use crate::context::AppContext;
use crate::governance::{Actor, Target as AuditTarget};
use crate::media::PageMedia;
use crate::module::Module;

/// The module's name (reserved).
pub const LISTINGS_MODULE: &str = "listings";
/// Define, change and delete listings (restricted).
pub const LISTINGS_ADMINISTER: &str = "listings.administer";
/// Audit actions.
pub const LISTING_UPDATE: &str = "listing.update";
pub const LISTING_DELETE: &str = "listing.delete";
/// The entity types listings may cover: those whose items have public pages.
pub const LISTED_TYPES: [&str; 2] = [crate::CONTENT, crate::terms::TERM];
/// Most database rows one request checks one by one while access hooks decide.
pub const MAX_SCANNED: usize = 500;
/// The internal address of listing pages.
pub const INTERNAL_PREFIX: &str = "/listing/";
/// The last segment of a feed's address.
pub const FEED_SEGMENT: &str = "feed";
/// The presentation name of a table or list of fields.
const FIELDS_PRESENTATION: &str = "listing";
/// How long an anonymous feed is kept (one of an older change counter is read by nobody).
const FEED_TTL: std::time::Duration = std::time::Duration::from_secs(3600);

/// The module: its permission (the routes are the admin module's).
#[derive(Debug, Clone, Copy, Default)]
pub struct ListingsModule;

#[async_trait::async_trait]
impl Module for ListingsModule {
    fn name(&self) -> &'static str {
        LISTINGS_MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[crate::system::SYSTEM]
    }

    fn permissions(&self) -> Vec<Permission> {
        permissions()
    }
}

/// The module's permissions.
pub fn permissions() -> Vec<Permission> {
    vec![
        Permission::new(LISTINGS_MODULE, LISTINGS_ADMINISTER, "Define listings")
            .description(
                "Create, change and delete listings — saved queries over content with their own \
                 public pages, feeds, pieces and web API reads — also through configuration \
                 import and export (`listing.*`). A listing shows every visitor only what they \
                 may view, but its page takes a site path and its criteria decide what is \
                 published together, so this is restricted.",
            )
            .restricted(),
    ]
}

// ---------------------------------------------------------------------------------------
// Documents
// ---------------------------------------------------------------------------------------

/// Listing `name` from `data`: unknown keys refused, named like its content.
pub fn parse(name: &str, data: &Value) -> std::result::Result<Listing, String> {
    let listing: Listing = serde_json::from_value(data.clone())
        .map_err(|error| format!("is not a listing: {error}"))?;
    let own = listing.document_name();
    if own != name {
        return Err(format!("describes `{own}`; the document must be named so"));
    }
    Ok(listing)
}

/// The problems of `listing` that need no site: its own checks and its entity type.
fn alone(listing: &Listing) -> ValidationErrors {
    let mut errors = listing.problems();
    if !LISTED_TYPES.contains(&listing.entity_type.as_str()) {
        errors.add(
            "entity_type",
            format!("listings cover {}", LISTED_TYPES.join(" or ")),
        );
    }
    errors
}

/// The configuration schema of `listing.*`: the document alone.
#[derive(Debug, Clone, Copy, Default)]
pub struct ListingSchema;

impl ConfigSchema for ListingSchema {
    fn prefix(&self) -> &str {
        DOCUMENT_PREFIX
    }

    fn validate(&self, name: &str, data: &Value, _current: Option<&Value>) -> ValidationErrors {
        match parse(name, data) {
            Ok(listing) => alone(&listing),
            Err(problem) => {
                let mut errors = ValidationErrors::new();
                errors.add("", problem);
                errors
            }
        }
    }
}

/// Every stored listing that parses (a malformed one is logged and left out), cached until a
/// change passes the authority gate (every listing change and import does).
pub async fn stored(ctx: &AppContext) -> Result<Vec<Listing>> {
    let load = || async {
        let mut out = Vec::new();
        for (name, data) in ctx.config.list(DOCUMENT_PREFIX).await? {
            match parse(&name, &data) {
                Ok(listing) => out.push(listing),
                Err(problem) => {
                    tracing::error!(document = %name, %problem, "a stored listing is malformed; it is left out");
                }
            }
        }
        Ok::<_, Error>(out)
    };
    let cached = ctx
        .pages
        .kernel_bin()
        .get_or_compute_json("listings", || async {
            Ok(Computed::value(
                load().await?,
                vec![crate::pages::authority_tag()?],
            ))
        })
        .await;
    match cached {
        Ok(Some(listings)) => Ok(listings),
        Ok(None) => load().await,
        Err(error) => {
            tracing::warn!(%error, "the cache failed; reading the listings directly");
            load().await
        }
    }
}

/// Listing `name` (not found when there is none).
pub async fn get(ctx: &AppContext, name: &str) -> Result<Listing> {
    stored(ctx)
        .await?
        .into_iter()
        .find(|listing| listing.name.as_str() == name)
        .ok_or_else(|| Error::not_found("listing"))
}

/// What a page path is checked against: how the site cleans paths, the languages whose alias
/// slots it must not take, and the database to read aliases and redirects from (the gate's,
/// during an import).
struct PathRules {
    transliterate: bool,
    codes: Vec<String>,
    db: corlith_db::Db,
}

impl PathRules {
    /// The site's rules as stored now.
    async fn site(ctx: &AppContext) -> Result<Self> {
        let languages = ctx.languages.settings().await?;
        Ok(Self {
            transliterate: ctx.paths.settings().await?.transliterate,
            codes: languages
                .languages
                .iter()
                .map(|language| language.code.clone())
                .collect(),
            db: ctx.db.clone(),
        })
    }
}

/// Why `path` cannot be listing `own`'s page path, if it cannot: it must be an alias-like
/// path as stored (cleaned, canonical, no reserved prefix) that no alias in any language, no
/// redirect and no other listing in `listings` holds.
async fn path_problems(
    ctx: &AppContext,
    rules: &PathRules,
    path: &str,
    own: &MachineName,
    listings: &[Listing],
) -> Result<Vec<String>> {
    let cleaned = match corlith_paths::slug::clean_alias(path, rules.transliterate) {
        Ok(cleaned) => cleaned,
        Err(error) => return Ok(vec![error.to_string()]),
    };
    let mut problems = Vec::new();
    if cleaned != path {
        problems.push(format!("write it as `{cleaned}`"));
        return Ok(problems);
    }
    if let Some(prefix) = ctx.paths.reserved().reserved_by(path) {
        problems.push(format!(
            "starts with `{prefix}`, which the site's own pages use"
        ));
        return Ok(problems);
    }
    let store = corlith_paths::PathStore::new(rules.db.clone());
    let mut codes = vec![corlith_paths::NO_LANGUAGE.to_owned()];
    codes.extend(rules.codes.iter().cloned());
    for code in &codes {
        if store.alias_at(code, path).await?.is_some() {
            problems.push("is the address of an item".to_owned());
            break;
        }
    }
    for code in &codes {
        if store.redirect_at(code, path).await?.is_some() {
            problems.push("is the source of a redirect".to_owned());
            break;
        }
    }
    let taken = listings.iter().any(|other| {
        &other.name != own && other.page.as_ref().is_some_and(|page| page.path == path)
    });
    if taken {
        problems.push("is another listing's page".to_owned());
    }
    Ok(problems)
}

/// The problems of `listing` on this site: its own checks, against its bundles (stored), the
/// presentation it shows results in, and its page path against `listings` (the others).
pub async fn check_site(
    ctx: &AppContext,
    listing: &Listing,
    listings: &[Listing],
) -> Result<ValidationErrors> {
    let mut errors = alone(listing);
    if !errors.get("entity_type").is_empty() {
        return Ok(errors);
    }
    let bundles = ctx.bundles.list(&listing.entity_type).await?;
    for (key, messages) in listing.problems_against(&bundles).iter() {
        for message in messages {
            if !errors.get(key).contains(message) {
                errors.add(key, message.clone());
            }
        }
    }
    if let Some(name) = listing.show.presentation() {
        for bundle in bundles
            .iter()
            .filter(|bundle| listing.bundles.contains(&bundle.name))
        {
            match ctx.display.presentation(bundle, name).await {
                Ok(_) => {}
                Err(Error::NotFound(_)) => {
                    errors.add(
                        "show.presentation",
                        format!("`{}` has no presentation `{name}`", bundle.name),
                    );
                }
                Err(error) => return Err(error),
            }
        }
    }
    if let Some(page) = &listing.page {
        let rules = PathRules::site(ctx).await?;
        for problem in path_problems(ctx, &rules, &page.path, &listing.name, listings).await? {
            errors.add("page.path", problem);
        }
    }
    Ok(errors)
}

/// Why `listing`'s page path collides with one of `others`, if it does.
fn path_taken(listing: &Listing, others: &[Listing]) -> bool {
    listing.page.as_ref().is_some_and(|page| {
        others.iter().any(|other| {
            other.name != listing.name
                && other
                    .page
                    .as_ref()
                    .is_some_and(|theirs| theirs.path == page.path)
        })
    })
}

/// Store `listing` as `actor` (`listings.administer`): `create` refuses a name in use, an
/// update one that is not. Checked first ([`check_site`]); audited [`LISTING_UPDATE`] with
/// the listing before and after.
pub async fn save(
    ctx: &AppContext,
    actor: &Actor,
    listing: Listing,
    create: bool,
) -> Result<Listing> {
    let name = listing.document_name();
    // Everything that reads the site is checked before the lock (a check holding the gate's
    // connection must not wait for another).
    check_site(ctx, &listing, &stored(ctx).await?)
        .await?
        .into_result()?;
    let lock = ctx.governance.lock().await?;
    lock.require(actor, LISTINGS_ADMINISTER).await?;
    let config = ctx.config.on(lock.db());
    let before = config.get(&name).await?;
    match (&before, create) {
        (Some(_), true) => return Err(Error::invalid("name", "is used by another listing")),
        (None, false) => return Err(Error::not_found("listing")),
        _ => {}
    }
    // The other listings as stored now, under the lock: no two can take one path.
    let others: Vec<Listing> = config
        .list(DOCUMENT_PREFIX)
        .await?
        .iter()
        .filter_map(|(document, data)| parse(document, data).ok())
        .filter(|other| other.name != listing.name)
        .collect();
    if create && others.len() >= MAX_LISTINGS {
        return Err(Error::invalid(
            "name",
            format!("a site has at most {MAX_LISTINGS} listings"),
        ));
    }
    if path_taken(&listing, &others) {
        return Err(Error::invalid("page.path", "is another listing's page"));
    }
    config
        .set(
            &name,
            &serde_json::to_value(&listing).map_err(Error::internal)?,
        )
        .await?;
    drop(config);
    lock.record(
        actor,
        LISTING_UPDATE,
        AuditTarget::config(&name),
        json!({ "before": before, "after": listing }),
    )
    .await?;
    lock.release().await?;
    invalidate(ctx, &name).await;
    Ok(listing)
}

/// Delete listing `name` as `actor`, audited [`LISTING_DELETE`]. Placements naming it leave
/// its piece out from then on.
pub async fn delete(ctx: &AppContext, actor: &Actor, name: &str) -> Result<()> {
    let name = MachineName::new(name).map_err(|_| Error::not_found("listing"))?;
    let document = Listing::document(name.as_str());
    let lock = ctx.governance.lock().await?;
    lock.require(actor, LISTINGS_ADMINISTER).await?;
    let config = ctx.config.on(lock.db());
    let Some(before) = config.get(&document).await? else {
        return Err(Error::not_found("listing"));
    };
    config.delete(&document).await?;
    drop(config);
    lock.record(
        actor,
        LISTING_DELETE,
        AuditTarget::config(&document),
        json!({ "before": before }),
    )
    .await?;
    lock.release().await?;
    invalidate(ctx, &document).await;
    Ok(())
}

async fn invalidate(ctx: &AppContext, document: &str) {
    match Tag::config(document) {
        Ok(tag) => {
            if let Err(error) = ctx.cache.invalidate_tags(&[tag]).await {
                tracing::warn!(%error, "the cache invalidation after a listing change failed; it stays pending");
            }
        }
        Err(error) => tracing::warn!(%error, "a listing's cache tag could not be made"),
    }
}

/// A configuration import's listings, checked against the bundles they cover (the imported
/// version when the import has one, else the stored one), the presentations they name, and
/// the site's paths (no two imported listings, alias, redirect or reserved prefix share one).
/// An import is authoritative for `listing.*`: the imported listings are all there will be.
pub(crate) async fn check_import(
    ctx: &AppContext,
    db: &corlith_db::Db,
    documents: &BTreeMap<String, Value>,
    stored: &BTreeMap<String, Value>,
) -> Result<()> {
    let mut errors = ValidationErrors::new();
    // The paths settings and languages the import leaves (its own, else the stored ones),
    // and the aliases and redirects read on the gate's connection.
    let document = |name: &str| documents.get(name).or_else(|| stored.get(name));
    let rules = PathRules {
        transliterate: document(corlith_paths::config::SETTINGS_DOCUMENT)
            .and_then(|value| {
                serde_json::from_value::<corlith_paths::PathSettings>(value.clone()).ok()
            })
            .unwrap_or_default()
            .transliterate,
        codes: document(crate::language::SETTINGS_DOCUMENT)
            .and_then(|value| {
                serde_json::from_value::<crate::language::LanguageSettings>(value.clone()).ok()
            })
            .unwrap_or_default()
            .languages
            .into_iter()
            .map(|language| language.code)
            .collect(),
        db: db.clone(),
    };
    let imported: Vec<Listing> = documents
        .iter()
        .filter(|(name, _)| name.starts_with(DOCUMENT_PREFIX))
        // Malformed documents are refused by the schema with their own message.
        .filter_map(|(name, data)| parse(name, data).ok())
        .collect();
    let bundle_of = |entity_type: &MachineName, bundle: &MachineName| -> Option<Bundle> {
        let document = Bundle::config_name(entity_type, bundle);
        documents
            .get(&document)
            .or_else(|| stored.get(&document))
            .and_then(|data| serde_json::from_value::<Bundle>(data.clone()).ok())
    };
    for listing in &imported {
        let name = listing.document_name();
        let mut problems = alone(listing);
        let bundles: Vec<Bundle> = listing
            .bundles
            .iter()
            .filter_map(|bundle| bundle_of(&listing.entity_type, bundle))
            .collect();
        problems = merge(problems, listing.problems_against(&bundles));
        if let Some(presentation) = listing.show.presentation()
            && !matches!(
                presentation,
                corlith_display::FULL | corlith_display::SUMMARY
            )
        {
            for bundle in &bundles {
                let document = Presentation::document(
                    bundle.entity_type.as_str(),
                    bundle.name.as_str(),
                    presentation,
                );
                if !documents.contains_key(&document) && !stored.contains_key(&document) {
                    problems.add(
                        "show.presentation",
                        format!("`{}` has no presentation `{presentation}`", bundle.name),
                    );
                }
            }
        }
        if let Some(page) = &listing.page {
            for problem in path_problems(ctx, &rules, &page.path, &listing.name, &imported).await? {
                problems.add("page.path", problem);
            }
        }
        for (key, messages) in problems.iter() {
            for message in messages {
                errors.add(name.clone(), format!("{key}: {message}"));
            }
        }
    }
    if imported.len() > MAX_LISTINGS {
        errors.add(
            DOCUMENT_PREFIX.trim_end_matches('.'),
            format!("a site has at most {MAX_LISTINGS} listings"),
        );
    }
    errors
        .into_result()
        .map_err(crate::config_transfer::on_archive)
}

fn merge(mut into: ValidationErrors, from: ValidationErrors) -> ValidationErrors {
    for (key, messages) in from.iter() {
        for message in messages {
            if !into.get(key).contains(message) {
                into.add(key, message.clone());
            }
        }
    }
    into
}

// ---------------------------------------------------------------------------------------
// Addresses
// ---------------------------------------------------------------------------------------

/// What a page address names: a listing's page, its page with the address parameter's
/// value, or its feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rest {
    Page,
    Value(String),
    Feed,
}

/// A listing page path, resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Routed {
    pub name: MachineName,
    /// The listing's page path.
    pub path: String,
    pub rest: Rest,
}

impl Routed {
    /// The internal address the request is re-dispatched to.
    pub fn internal(&self) -> String {
        match &self.rest {
            Rest::Page => format!("{INTERNAL_PREFIX}{}", self.name),
            Rest::Value(value) => format!("{INTERNAL_PREFIX}{}/{value}", self.name),
            Rest::Feed => format!("{INTERNAL_PREFIX}{}/{FEED_SEGMENT}", self.name),
        }
    }
}

/// The listing page the canonical path `canonical` is, if it is one: the page itself, the page
/// with one more segment when the listing takes an address parameter, `<path>/feed` when it
/// has a feed.
pub async fn route(ctx: &AppContext, canonical: &str) -> Result<Option<Routed>> {
    Ok(stored(ctx)
        .await?
        .iter()
        .find_map(|listing| routed(listing, canonical)))
}

/// What of `listing`'s pages the canonical path `canonical` is, if any ([`route`]).
fn routed(listing: &Listing, canonical: &str) -> Option<Routed> {
    let page = listing.page.as_ref()?;
    let routed = |rest| Routed {
        name: listing.name.clone(),
        path: page.path.clone(),
        rest,
    };
    if canonical == page.path {
        return Some(routed(Rest::Page));
    }
    let segment = canonical
        .strip_prefix(page.path.as_str())
        .and_then(|rest| rest.strip_prefix('/'))
        .filter(|segment| !segment.is_empty() && !segment.contains('/'))?;
    if segment == FEED_SEGMENT && page.feed != Feed::None {
        return Some(routed(Rest::Feed));
    }
    if listing.parameter.is_some() && segment != FEED_SEGMENT {
        return Some(routed(Rest::Value(segment.to_owned())));
    }
    None
}

/// The most [`shadowed`] reports.
pub const MAX_SHADOWED: usize = 500;

/// A stored alias or redirect that a listing's page answers instead (listings resolve first):
/// one created at that path after the listing was saved, or under it once the listing took an
/// address parameter or a feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shadowed {
    /// The listing whose page answers the path.
    pub listing: MachineName,
    pub path: String,
    pub langcode: String,
    /// The item the alias names; `None` for a redirect.
    pub item: Option<(String, Uuid)>,
}

/// Every alias and redirect a listing's page shadows ([`Shadowed`]), at most
/// [`MAX_SHADOWED`]. Reported by `corlith db check-paths`; nothing is changed.
pub async fn shadowed(ctx: &AppContext) -> Result<Vec<Shadowed>> {
    const PAGE: u64 = 200;
    let store = ctx.paths.store();
    let mut out = Vec::new();
    for listing in stored(ctx).await? {
        let Some(page) = &listing.page else {
            continue;
        };
        let mut offset = 0;
        loop {
            let found = store.list_aliases(&page.path, offset, PAGE).await?;
            out.extend(
                found
                    .items
                    .iter()
                    .filter(|alias| routed(&listing, &alias.path).is_some())
                    .map(|alias| Shadowed {
                        listing: listing.name.clone(),
                        path: alias.path.clone(),
                        langcode: alias.langcode.clone(),
                        item: Some((alias.entity_type.clone(), alias.entity_id)),
                    }),
            );
            offset += PAGE;
            if found.items.is_empty() || offset >= found.total || out.len() >= MAX_SHADOWED {
                break;
            }
        }
        let mut offset = 0;
        loop {
            let found = store.list_redirects(&page.path, offset, PAGE).await?;
            out.extend(
                found
                    .items
                    .iter()
                    .filter(|redirect| routed(&listing, &redirect.source).is_some())
                    .map(|redirect| Shadowed {
                        listing: listing.name.clone(),
                        path: redirect.source.clone(),
                        langcode: redirect.langcode.clone(),
                        item: None,
                    }),
            );
            offset += PAGE;
            if found.items.is_empty() || offset >= found.total || out.len() >= MAX_SHADOWED {
                break;
            }
        }
    }
    out.truncate(MAX_SHADOWED);
    Ok(out)
}

/// Inserted into a request the fallback re-dispatched from a listing's page path: the path
/// the visitor used (a direct visit of the internal address redirects there).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViaPath(pub String);

/// The [`ViaPath`] of a request, if the fallback re-dispatched it (an extractor that never
/// fails).
#[derive(Debug, Clone, Default)]
pub struct Via(pub Option<String>);

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for Via {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> std::result::Result<Self, std::convert::Infallible> {
        Ok(Self(
            parts.extensions.get::<ViaPath>().map(|via| via.0.clone()),
        ))
    }
}

/// The addresses of `items` (of `entity_type`) in language `code` for `principal`, prefixed:
/// content items as [`crate::language::translation::addresses_for`] builds them (the alias in
/// that language only when `principal` may view that translation, else the original's, else
/// `/content/<id>`), terms at `/term/<id>`.
pub async fn addresses(
    ctx: &AppContext,
    principal: &Principal,
    entity_type: &str,
    ids: &[Uuid],
    code: &str,
) -> Result<Map<String, Value>> {
    let languages = ctx.languages.settings().await?;
    let paths: Vec<(Uuid, String)> = if entity_type == crate::CONTENT {
        crate::language::translation::addresses_for(ctx, principal, ids, code)
            .await?
            .into_iter()
            .collect()
    } else if entity_type == crate::terms::TERM {
        ids.iter()
            .map(|id| (*id, format!("/term/{}", id.hyphenated())))
            .collect()
    } else {
        Vec::new()
    };
    Ok(paths
        .into_iter()
        .map(|(id, path)| {
            (
                id.hyphenated().to_string(),
                Value::String(languages.localized_path(code, &path)),
            )
        })
        .collect())
}

// ---------------------------------------------------------------------------------------
// Running
// ---------------------------------------------------------------------------------------

/// A listing ready to run: its bundles, their fields, what is withdrawn and whether it can
/// run at all.
#[derive(Debug, Clone)]
pub struct Prepared {
    /// The definition with the visitor filters and sorts withdrawn that use a field a viewer
    /// could be refused.
    pub listing: Listing,
    /// Its bundles that exist.
    pub bundles: Vec<Bundle>,
    pub fields: FieldMap,
    /// Why it shows nothing, if it does not run.
    pub unavailable: Option<String>,
    /// Whether access hooks decide on its items (rows are then checked one by one).
    pub checked: bool,
}

/// `listing` prepared for running (see the module documentation on field access).
pub async fn prepare(ctx: &AppContext, listing: &Listing) -> Result<Prepared> {
    let mut bundles = Vec::new();
    for name in &listing.bundles {
        match ctx.bundles.get(&listing.entity_type, name).await {
            Ok(bundle) => bundles.push(bundle),
            Err(Error::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
    }
    let mut prepared = Prepared {
        listing: listing.clone(),
        bundles: Vec::new(),
        fields: FieldMap::default(),
        unavailable: None,
        checked: false,
    };
    if bundles.is_empty() || !LISTED_TYPES.contains(&listing.entity_type.as_str()) {
        prepared.unavailable = Some("its content types no longer exist".to_owned());
        return Ok(prepared);
    }
    let fields = match FieldMap::of(&bundles) {
        Ok(fields) => fields,
        Err(problem) => {
            prepared.unavailable = Some(problem);
            return Ok(prepared);
        }
    };
    // Field access: bundles some viewer may be refused fields of.
    let hooked: BTreeSet<MachineName> = bundles
        .iter()
        .filter(|bundle| ctx.display.field_access_hooked(bundle))
        .map(|bundle| bundle.name.clone())
        .collect();
    let hidable = |field: &MachineName| {
        fields
            .holders(field)
            .iter()
            .any(|holder| hooked.contains(holder))
    };
    if listing.fixed_fields().iter().any(hidable) {
        prepared.unavailable = Some(
            "it selects or sorts on fields some visitors may not see (field access handlers \
             are subscribed for its content types)"
                .to_owned(),
        );
    }
    prepared
        .listing
        .visitor_filters
        .retain(|filter| !filter.field.as_ref().is_some_and(hidable));
    prepared.listing.visitor_sorts.retain(|choice| {
        !choice
            .sort
            .iter()
            .any(|sort| sort.field.as_ref().is_some_and(hidable))
    });
    // Access hooks: while any may decide, the database restriction is not the whole decision.
    prepared.checked = bundles.iter().any(|bundle| {
        let names = crate::access::access_hooks(&bundle.entity_type, &bundle.name);
        !matches!(ctx.hooks.idle(names.iter().map(String::as_str)), Ok(true))
    });
    prepared.bundles = bundles;
    prepared.fields = fields;
    Ok(prepared)
}

/// What a run is asked for.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub input: &'a VisitorInput,
    /// The address parameter's value (checked by the caller).
    pub parameter: Option<Uuid>,
    /// Fewer results than the page size (a piece).
    pub limit: Option<u32>,
    /// The language results are shown in (the request's when `None`).
    pub language: Option<&'a str>,
}

/// One page of results.
#[derive(Debug, Clone, Default)]
pub struct Results {
    /// Each item as the viewer sees it in the page's language (after the `load` hooks).
    pub items: Vec<Entity>,
    /// How many there are in all; `None` while access hooks decide (see the module
    /// documentation).
    pub total: Option<u64>,
    /// The page shown, from 0.
    pub page: u64,
    pub page_size: u32,
    /// Whether a later page has results.
    pub more: bool,
}

impl Results {
    /// How many pages there are (`None` without a total), at most [`MAX_PAGES`].
    pub fn pages(&self) -> Option<u64> {
        self.total.map(|total| last_page(total, self.page_size) + 1)
    }
}

/// The last page (from 0) of `total` results in pages of `size`, at most [`MAX_PAGES`]` - 1`.
pub fn last_page(total: u64, size: u32) -> u64 {
    (total.saturating_sub(1) / u64::from(size.max(1))).min(MAX_PAGES - 1)
}

/// The query of `prepared` for `principal` (before access restrictions, which
/// `EntityAccess::query` adds), unpaged.
fn query(
    prepared: &Prepared,
    principal: &Principal,
    request: &Request<'_>,
    code: &str,
    site_language: &str,
) -> Result<EntityQuery> {
    let listing = &prepared.listing;
    let cx = Context {
        now: Utc::now(),
        viewer: principal.user_id(),
        language: code,
        site_language,
    };
    let invalid = |problem: String| Error::invalid("listing", problem);
    let mut query = EntityQuery::new(listing.entity_type.clone())
        .bundles(prepared.bundles.iter().map(|bundle| bundle.name.clone()))
        .restrict(
            listing
                .restriction(&prepared.fields, &cx)
                .map_err(invalid)?,
        );
    if let Some(visitor) = request
        .input
        .restriction(listing, &prepared.fields, &cx)
        .map_err(invalid)?
    {
        query = query.restrict(visitor);
    }
    if let Some(value) = request.parameter
        && let Some(restriction) = listing.parameter_restriction(value)
    {
        query = query.restrict(restriction);
    }
    for (key, direction) in request.input.sort_keys(listing) {
        query = query.sort(key, direction);
    }
    Ok(query)
}

/// The page size of `request` on `prepared`.
fn size_of(prepared: &Prepared, request: &Request<'_>) -> u32 {
    request
        .limit
        .map_or(prepared.listing.page_size, |limit| {
            limit.min(prepared.listing.page_size)
        })
        .clamp(1, MAX_PAGE_SIZE)
}

/// How many results `principal` would be shown in all (`None` while access hooks decide, or
/// when the listing does not run): the same restrictions the results run under.
pub async fn count(
    ctx: &AppContext,
    principal: &Principal,
    prepared: &Prepared,
    request: &Request<'_>,
) -> Result<Option<u64>> {
    if prepared.unavailable.is_some() {
        return Ok(Some(0));
    }
    if prepared.checked {
        return Ok(None);
    }
    let (code, settings) = language(ctx, request.language).await?;
    let query = query(prepared, principal, request, &code, &settings.default)?.limit(1);
    Ok(Some(ctx.entity_access.query(principal, query).await?.total))
}

async fn language(
    ctx: &AppContext,
    wanted: Option<&str>,
) -> Result<(String, crate::language::LanguageSettings)> {
    let (code, settings) = crate::language::translation::now(ctx).await?;
    Ok((wanted.map_or(code, str::to_owned), settings))
}

/// One page of `prepared`'s results for `principal` (see the module documentation): every
/// row restricted in the database, then through the full view decision, in the version the
/// viewer sees in the language.
pub async fn run(
    ctx: &AppContext,
    principal: &Principal,
    prepared: &Prepared,
    request: &Request<'_>,
) -> Result<Results> {
    let size = size_of(prepared, request);
    let page = request.input.page.min(MAX_PAGES - 1);
    let mut results = Results {
        page,
        page_size: size,
        ..Results::default()
    };
    if prepared.unavailable.is_some() {
        results.total = Some(0);
        return Ok(results);
    }
    let (code, settings) = language(ctx, request.language).await?;
    let query = query(prepared, principal, request, &code, &settings.default)?;
    let offset = page * u64::from(size);
    if !prepared.checked {
        let found = ctx
            .entity_access
            .query(principal, query.limit(size).offset(offset))
            .await?;
        results.total = Some(found.total);
        results.more = offset + (found.items.len() as u64) < found.total && page + 1 < MAX_PAGES;
        results.items = visible(ctx, principal, &found.items, &code).await?;
        return Ok(results);
    }
    // Access hooks decide: rows one by one, from the start, at most `MAX_SCANNED`.
    let wanted = usize::try_from(offset + u64::from(size) + 1).unwrap_or(usize::MAX);
    let mut shown: Vec<Entity> = Vec::new();
    let mut scanned = 0usize;
    let mut position = 0u64;
    while shown.len() < wanted && scanned < MAX_SCANNED {
        let batch = u32::try_from((MAX_SCANNED - scanned).min(corlith_entity::MAX_LIMIT as usize))
            .unwrap_or(corlith_entity::MAX_LIMIT);
        let found = ctx
            .entity_access
            .query(principal, query.clone().limit(batch).offset(position))
            .await?;
        if found.items.is_empty() {
            break;
        }
        scanned += found.items.len();
        position += found.items.len() as u64;
        shown.extend(visible(ctx, principal, &found.items, &code).await?);
        if position >= found.total {
            break;
        }
    }
    let start = usize::try_from(offset)
        .unwrap_or(usize::MAX)
        .min(shown.len());
    let end = (start + size as usize).min(shown.len());
    results.more = shown.len() > end && page + 1 < MAX_PAGES;
    results.items = shown.drain(start..end).collect();
    Ok(results)
}

/// The versions of `rows` (as a restricted listing read them) `principal` may view in language
/// `code`, in order: each decided on the stored row like the item's own page (rows that are
/// not visible are left out).
async fn visible(
    ctx: &AppContext,
    principal: &Principal,
    rows: &[Entity],
    code: &str,
) -> Result<Vec<Entity>> {
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let stored: BTreeMap<Uuid, Entity> = ctx
        .entities
        .get_many_raw(&ids)
        .await?
        .into_iter()
        .map(|row| (row.id, row))
        .collect();
    let mut out = Vec::with_capacity(rows.len());
    for id in ids {
        let Some(row) = stored.get(&id) else {
            continue;
        };
        if let Some(version) =
            crate::language::translation::shown(ctx, principal, row, Some(code)).await?
        {
            out.push(version);
        }
    }
    Ok(out)
}

/// Whether `principal` may view item `id` as the parameter of a term listing: a term of the
/// sets the field references that the viewer may view (anything else: not found).
pub async fn term_parameter(
    ctx: &AppContext,
    principal: &Principal,
    prepared: &Prepared,
    id: Uuid,
) -> Result<Option<Entity>> {
    let Some(AddressParameter::Term { field, .. }) = &prepared.listing.parameter else {
        return Ok(None);
    };
    let stored = match ctx.entities.get_raw(id).await {
        Ok(stored) => stored,
        Err(Error::NotFound(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    if stored.entity_type.as_str() != crate::terms::TERM || stored.is_translation() {
        return Ok(None);
    }
    let sets: Vec<String> = prepared
        .fields
        .definition(field)
        .and_then(|definition| definition.settings.get("target_bundles"))
        .and_then(Value::as_array)
        .map(|sets| {
            sets.iter()
                .filter_map(|set| set.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if !sets.is_empty() && !sets.contains(&stored.bundle.to_string()) {
        return Ok(None);
    }
    crate::language::translation::shown(ctx, principal, &stored, None).await
}

/// The results shown: each item's values cut to what its tree shows, its render tree, and
/// the files the trees show.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    pub items: Vec<Entity>,
    /// Item id → render tree.
    pub trees: Map<String, Value>,
    pub media: PageMedia,
}

/// A table or list of `fields` of `bundle`: each through its type's default presenter.
fn fields_presentation(
    ctx: &AppContext,
    bundle: &Bundle,
    fields: &[MachineName],
    layout: Layout,
) -> Result<Presentation> {
    let registry = ctx.display.registry();
    let components: Vec<Component> = fields
        .iter()
        .filter_map(|name| {
            let definition = bundle.field(name.as_str())?;
            let presenter = registry.default_presenter(definition)?;
            Some(Component {
                field: name.clone(),
                presenter: MachineName::new(presenter.name()).ok()?,
                settings: Value::Object(Map::new()),
                label: match layout {
                    Layout::Table => LabelPlacement::None,
                    Layout::List => LabelPlacement::Beside,
                },
                section: None,
            })
        })
        .collect();
    let hidden = bundle
        .fields
        .iter()
        .map(|field| field.name.clone())
        .filter(|field| !fields.contains(field))
        .collect();
    Ok(Presentation {
        entity_type: bundle.entity_type.clone(),
        bundle: bundle.name.clone(),
        name: MachineName::new(FIELDS_PRESENTATION)?,
        label: "Listing".to_owned(),
        components,
        hidden,
        sections: Vec::new(),
    })
}

/// `results` shown to `principal` as `prepared` says: through a presentation (its render tree,
/// with the viewer's field access) or as a table or list of chosen fields.
pub async fn show(
    ctx: &AppContext,
    principal: &Principal,
    prepared: &Prepared,
    results: &Results,
) -> Result<Shown> {
    let mut shown = Shown::default();
    for item in &results.items {
        let Some(bundle) = prepared
            .bundles
            .iter()
            .find(|bundle| bundle.name == item.bundle)
        else {
            continue;
        };
        let presented = match &prepared.listing.show {
            Show::Presentation { .. } => {
                let name = prepared
                    .listing
                    .show
                    .presentation()
                    .unwrap_or(corlith_display::SUMMARY);
                match crate::presented::present(ctx, principal, item, bundle, name).await {
                    Err(Error::NotFound(_)) => {
                        crate::presented::present(
                            ctx,
                            principal,
                            item,
                            bundle,
                            corlith_display::SUMMARY,
                        )
                        .await?
                    }
                    other => other?,
                }
            }
            Show::Fields { fields, layout } => {
                let presentation = fields_presentation(ctx, bundle, fields, *layout)?;
                crate::presented::present_through(ctx, principal, item, bundle, &presentation)
                    .await?
            }
        };
        shown.trees.insert(
            item.id.to_string(),
            serde_json::to_value(&presented.tree).map_err(Error::internal)?,
        );
        shown.media.private |= presented.media.private;
        shown.media.files.extend(presented.media.files);
        shown.items.push(presented.entity);
    }
    Ok(shown)
}

/// The tags of a listing's output: the listing, its bundles and their lists, and the
/// authority tag (what decides who sees what).
pub fn tags(listing: &Listing, items: &[Entity]) -> Result<Vec<Tag>> {
    let mut tags = vec![
        Tag::config(&listing.document_name())?,
        crate::pages::authority_tag()?,
        Tag::entity_list(&listing.entity_type),
    ];
    for bundle in &listing.bundles {
        tags.push(Tag::config(&Bundle::config_name(
            &listing.entity_type,
            bundle,
        ))?);
    }
    for item in items {
        tags.push(Tag::entity(&listing.entity_type, item.id));
    }
    Ok(tags)
}

/// How the frontend shows a listing's results and what a visitor may choose (the
/// `listing` page prop and the piece's `listing`).
pub fn describe(
    prepared: &Prepared,
    language: &str,
    languages: &crate::language::LanguageSettings,
) -> Value {
    let listing = &prepared.listing;
    let show = match &listing.show {
        Show::Presentation { .. } => json!({
            "style": "presentation",
            "presentation": listing.show.presentation(),
        }),
        Show::Fields { fields, layout } => json!({
            "style": "fields",
            "layout": layout,
            "fields": fields
                .iter()
                .map(|field| {
                    let label = prepared
                        .fields
                        .definition(field)
                        .map_or_else(|| field.to_string(), |definition| definition.label.clone());
                    json!({ "name": field, "label": label })
                })
                .collect::<Vec<_>>(),
        }),
    };
    let filters: Vec<Value> = listing
        .visitor_filters
        .iter()
        .map(|filter| {
            let input = match (
                filter.on,
                filter.field.as_ref().and_then(|f| prepared.fields.kind(f)),
            ) {
                _ if !filter.choices.is_empty() => "choice",
                (corlith_listing::On::Created | corlith_listing::On::Updated, _)
                | (_, Some(corlith_entity::FieldKind::DateTime)) => "date",
                (_, Some(corlith_entity::FieldKind::Number { .. })) => "number",
                (_, Some(corlith_entity::FieldKind::Boolean)) => "boolean",
                (corlith_listing::On::Author, _)
                | (_, Some(corlith_entity::FieldKind::Reference)) => "id",
                _ => "text",
            };
            json!({
                "key": filter.key,
                "label": filter.label,
                "input": input,
                "multiple": filter.op == corlith_listing::Op::In,
                "choices": filter.choices,
            })
        })
        .collect();
    let sorts: Vec<Value> = listing
        .visitor_sorts
        .iter()
        .map(|choice| json!({ "key": choice.key, "label": choice.label }))
        .collect();
    let (title, description, path, feed) = match &listing.page {
        Some(page) => (
            page.title.clone(),
            page.description.clone(),
            Some(languages.localized_path(language, &corlith_paths::encode(&page.path))),
            (page.feed != Feed::None).then(|| {
                languages.localized_path(
                    language,
                    &corlith_paths::encode(&format!("{}/{FEED_SEGMENT}", page.path)),
                )
            }),
        ),
        None => (
            listing.label.clone(),
            listing.description.clone(),
            None,
            None,
        ),
    };
    json!({
        "name": listing.name,
        "title": title,
        "description": description,
        "entity_type": listing.entity_type,
        "show": show,
        "empty_text": listing.empty_text,
        "paging": listing.paging,
        "visitor_filters": filters,
        "visitor_sorts": sorts,
        "path": path,
        "feed": feed,
    })
}

// ---------------------------------------------------------------------------------------
// Feeds
// ---------------------------------------------------------------------------------------

/// The feed of listing `name` in the request's language, as a visitor who is not signed in
/// sees it, whoever asks: `(content type, document)`; `None` when the listing has no feed.
pub async fn feed(ctx: &AppContext, name: &str) -> Result<Option<(&'static str, String)>> {
    let listing = match get(ctx, name).await {
        Ok(listing) => listing,
        Err(Error::NotFound(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let Some(page) = listing.page.clone() else {
        return Ok(None);
    };
    let kind = match page.feed {
        Feed::None => return Ok(None),
        Feed::Atom => "application/atom+xml; charset=utf-8",
        Feed::Rss => "application/rss+xml; charset=utf-8",
    };
    let anonymous = ctx.access.principal_for_session(None, 0).await?;
    let (code, languages) = crate::language::translation::now(ctx).await?;
    let compute = || async {
        let prepared = prepare(ctx, &listing).await?;
        let input = VisitorInput::default();
        let request = Request {
            input: &input,
            parameter: None,
            limit: None,
            language: Some(&code),
        };
        let results = run(ctx, &anonymous, &prepared, &request).await?;
        let ids: Vec<Uuid> = results.items.iter().map(|item| item.id).collect();
        let hrefs = addresses(ctx, &anonymous, listing.entity_type.as_str(), &ids, &code).await?;
        let entries: Vec<corlith_listing::feed::Entry> = results
            .items
            .iter()
            .filter_map(|item| {
                let href = hrefs.get(&item.id.hyphenated().to_string())?.as_str()?;
                Some(corlith_listing::feed::Entry {
                    title: item.title.clone(),
                    url: format!("{}{href}", ctx.paths.origin()),
                    published: item.created_at,
                    updated: item.updated_at,
                })
            })
            .collect();
        let page_url = format!(
            "{}{}",
            ctx.paths.origin(),
            languages.localized_path(&code, &corlith_paths::encode(&page.path))
        );
        let channel = corlith_listing::feed::Channel {
            title: page.title.clone(),
            description: page.description.clone(),
            feed_url: format!("{page_url}/{FEED_SEGMENT}"),
            page_url,
            language: code.clone(),
        };
        Ok::<_, Error>(match page.feed {
            Feed::Rss => corlith_listing::feed::rss(&channel, &entries),
            _ => corlith_listing::feed::atom(&channel, &entries),
        })
    };
    // Kept for anonymous visitors like their pages: keyed by the change counter.
    if ctx.pages.bypass_reason(&anonymous).is_some() {
        return Ok(Some((kind, compute().await?)));
    }
    let epoch = crate::plugins::decision_epoch(&ctx.db).await?;
    let tags = tags(&listing, &[])?;
    let cached = ctx
        .pages
        .kernel_bin()
        .get_or_compute_json(&format!("feed:e{epoch}:{name}:{code}"), || async {
            Ok(Computed {
                value: Some(compute().await?),
                ttl: Some(FEED_TTL),
                tags: tags.clone(),
            })
        })
        .await;
    let document = match cached {
        Ok(Some(document)) => document,
        Ok(None) => compute().await?,
        Err(error) => {
            tracing::warn!(%error, "the feed cache failed; building the feed directly");
            compute().await?
        }
    };
    Ok(Some((kind, document)))
}

/// A listing as the admin lists it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Row {
    pub name: MachineName,
    pub label: String,
    pub entity_type: MachineName,
    pub bundles: Vec<MachineName>,
    pub path: Option<String>,
    pub feed: Feed,
    pub api: bool,
}

impl From<&Listing> for Row {
    fn from(listing: &Listing) -> Self {
        Self {
            name: listing.name.clone(),
            label: listing.label.clone(),
            entity_type: listing.entity_type.clone(),
            bundles: listing.bundles.clone(),
            path: listing.page.as_ref().map(|page| page.path.clone()),
            feed: listing.page.as_ref().map_or(Feed::None, |page| page.feed),
            api: listing.api,
        }
    }
}

/// Whether `principal` may view `entity` (the item's own page's decision).
pub async fn may_view(ctx: &AppContext, principal: &Principal, entity: &Entity) -> Result<bool> {
    ctx.entity_access
        .allows(
            principal,
            Operation::View,
            &crate::access::Target::entity(entity),
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_bounded() {
        assert_eq!(last_page(0, 10), 0);
        assert_eq!(last_page(10, 10), 0);
        assert_eq!(last_page(11, 10), 1);
        assert_eq!(last_page(u64::MAX, 1), MAX_PAGES - 1);
        let results = Results {
            total: Some(25),
            page_size: 10,
            ..Results::default()
        };
        assert_eq!(results.pages(), Some(3));
        assert_eq!(Results::default().pages(), None);
    }

    #[test]
    fn routed_addresses_are_internal() {
        let routed = |rest| Routed {
            name: MachineName::new("news").expect("name"),
            path: "/news".to_owned(),
            rest,
        };
        assert_eq!(routed(Rest::Page).internal(), "/listing/news");
        assert_eq!(
            routed(Rest::Value("x".to_owned())).internal(),
            "/listing/news/x"
        );
        assert_eq!(routed(Rest::Feed).internal(), "/listing/news/feed");
    }

    #[test]
    fn documents_are_named_like_their_listing_and_cover_listed_types() {
        let data = json!({ "name": "news", "label": "News", "entity_type": "content", "bundles": ["article"] });
        assert!(parse("listing.news", &data).is_ok());
        assert!(parse("listing.other", &data).is_err());
        assert!(parse("listing.news", &json!({ "name": "news" })).is_err());
        let schema = ListingSchema;
        assert_eq!(schema.prefix(), "listing.");
        assert!(schema.validate("listing.news", &data, None).is_empty());
        let media =
            json!({ "name": "m", "label": "M", "entity_type": "media", "bundles": ["image"] });
        assert!(
            !schema
                .validate("listing.m", &media, None)
                .get("entity_type")
                .is_empty()
        );
        assert!(!schema.validate("listing.x", &data, None).get("").is_empty());
    }
}
