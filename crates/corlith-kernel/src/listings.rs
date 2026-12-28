//! Listings (`corlith-listing`), wired: stored, checked, routed and run for a viewer.
//!
//! * **Configuration.** `listing.<name>` documents, owned by the restricted
//!   `listings.administer`: exported and imported (each document checked alone by
//!   [`ListingSchema`], and against the subtypes it covers — from the same import or the stored
//!   ones — and the site's paths by [`check_import`]), changed only through the authority gate
//!   ([`save`], [`delete`]), audited `listing.update` / `listing.delete`. A change moves the
//!   decision epoch (every gate change does), so no cached page or piece outlives it.
//! * **Every result row passes the same view decision as the item's own page**
//!   ([`run`]): the query is restricted in the database to what the viewer may list
//!   (`EntityAccess::query`: role permissions and every `restrict_query` handler), then each
//!   row goes through `translation::shown` — the full decision (`EntityAccess::allows`: the
//!   access hooks, deny wins; a translation only where its original is visible) and the version
//!   the viewer sees in the page's language. While no access hook is subscribed for the
//!   listing's subtypes the database restriction *is* the decision, and `total` counts exactly
//!   the visible rows. While one is, rows are checked one by one and no total is given: a count
//!   of the database's rows could include items a hook hides.
//! * **Bounded cost** (fifteenth review F1). While rows are checked one by one, a request checks
//!   at most [`scan_budget`] rows (a few pages' worth, never more than [`MAX_SCANNED`]),
//!   whatever page or cursor it names: a later page starts where the one before it stopped
//!   ([`Continuation`]), never by scanning and discarding the pages before it. The position is
//!   sealed (AES-256-GCM under a per-site key, bound to the listing, the visitor's input, the
//!   address parameter, the language and the viewer: [`seal`], [`resume`]), so a visitor can
//!   neither forge one nor read how many hidden rows a page skipped. A page whose budget ran
//!   out before it was full is shown short, with a "more" marker and the next continuation;
//!   without a continuation a request starts at the first page.
//! * **Field access** ([`prepare`]): a listing never selects, sorts or counts on a field a
//!   viewer could be refused (`display::field_access_hooked`, eleventh review B3) — which
//!   items match, in which order and how many would reveal the hidden values. A definition
//!   whose own criteria, sort or parameter use such a field does not run (it shows nothing);
//!   visitor filters and sorts on such a field are withdrawn (not offered; the web API refuses
//!   them). Each result is then shown with the viewer's field access like every item.
//! * **Referenced items** (`through`): what a listing asks of an item a reference names — in a
//!   condition, a sort key, a visitor's filter, a group or a column — is asked of the items the
//!   viewer may view only (`EntityAccess::reach`, the module `referenced`), by the decision of
//!   the items' own pages. One they may not view is as good as not referenced everywhere, and the
//!   field access rule holds for its fields as for the listed items'.
//! * **Groups** ([`grouped`]): items counted and summed up by a value or a referenced item they
//!   share. Only items the viewer may view are counted; where access hooks decide one by one and
//!   there are more items than one request looks at, the groups are named without any figure.
//! * **Paths** ([`route`]): a listing's page path is resolved by the router's fallback before
//!   aliases, and re-dispatched to `/listing/<name>`, `/listing/<name>/<value>` (the address
//!   parameter) or `/listing/<name>/feed`. Every path it answers — the page, one segment below
//!   it when it takes a parameter, `<path>/feed` when it has a feed — is **claimed** in the
//!   paths store ([`claim_of`], `corlith_paths::store::claim_paths`) under the paths' write
//!   lock when it is saved or imported (fifteenth review F7): a claim over a stored alias,
//!   redirect or another listing's claim is refused, and alias and redirect writers (manual or
//!   generated) refuse, or suffix away from, a claimed path — one answer to "is this path
//!   taken" for every writer.
//! * **Feeds** ([`feed`]) are built for a visitor who is not signed in, whoever asks: they
//!   expose only what anonymous visitors may view, and only titles, addresses and times.

mod groups;
mod referenced;

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, DurationRound, TimeDelta, Utc};
use corlith_auth::Principal;
use corlith_cache::{Computed, Tag};
use corlith_core::{Error, Identifier, Permission, Result, Text, ValidationErrors, msg};
use corlith_display::{Component, LabelPlacement, Presentation};
use corlith_entity::{ConfigSchema, Entity, EntityQuery, Subtype};
use corlith_listing::{
    AddressParameter, Context, Criterion, DOCUMENT_PREFIX, Feed, FieldMap, Layout, Listing,
    MAX_LISTINGS, MAX_PAGE_SIZE, MAX_PAGES, On, Op, Show, ShownField, SortSpec, Used, VisitorInput,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::access::Operation;
use crate::context::AppContext;
use crate::governance::{Actor, Target as AuditTarget};
use crate::media::PageMedia;
use crate::module::Module;

pub use groups::{Grouped, grouped};

/// The module's name (reserved).
pub const LISTINGS_MODULE: &str = "listings";
/// Define, change and delete listings (restricted).
pub const LISTINGS_ADMINISTER: &str = "listings.administer";
/// Audit actions.
pub const LISTING_UPDATE: crate::governance::AuditAction =
    crate::governance::actions::LISTING_UPDATE;
pub const LISTING_DELETE: crate::governance::AuditAction =
    crate::governance::actions::LISTING_DELETE;
/// The entity types listings may cover: those whose items have public pages.
pub const LISTED_TYPES: [&str; 2] = [crate::CONTENT, crate::terms::TERM];
/// Most database rows one request checks one by one while access hooks decide
/// ([`scan_budget`]).
pub const MAX_SCANNED: usize = 200;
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
        Permission::new(
            LISTINGS_MODULE,
            LISTINGS_ADMINISTER,
            msg!("kernel-listings-permission"),
        )
        .description(msg!("kernel-listings-permission-description"))
        .restricted(),
    ]
}

// ---------------------------------------------------------------------------------------
// Documents
// ---------------------------------------------------------------------------------------

/// Listing `name` from `data`: unknown keys refused, named like its content.
pub fn parse(name: &str, data: &Value) -> std::result::Result<Listing, Text> {
    let listing: Listing = serde_json::from_value(data.clone()).map_err(|error| {
        Text::from(msg!(
            "kernel-listings-not-a-listing",
            error = error.to_string()
        ))
    })?;
    let own = listing.document_name();
    if own != name {
        return Err(msg!("kernel-named-so", name = own).into());
    }
    Ok(listing)
}

/// Whether a listing may cover `entity_type`: one of [`LISTED_TYPES`], and never a closed type
/// ([`corlith_core::is_closed_entity_type`]).
fn listed(entity_type: &str) -> bool {
    !corlith_core::is_closed_entity_type(entity_type) && LISTED_TYPES.contains(&entity_type)
}

/// The problems of `listing` that need no site: its own checks and its entity type.
fn alone(listing: &Listing) -> ValidationErrors {
    let mut errors = listing.problems();
    if !listed(listing.entity_type.as_str()) {
        errors.add(
            "entity_type",
            msg!(
                "kernel-listings-cover",
                first = LISTED_TYPES[0],
                second = LISTED_TYPES[1]
            ),
        );
    }
    errors
}

/// The configuration schema of `listing.*`: the document alone.
#[derive(Debug, Clone, Copy, Default)]
pub struct ListingSchema;

/// The translatable members of a listing document: its label, description and empty text,
/// its page's title and description, and the labels of its visitor filters (keyed by key),
/// their choices (keyed by value) and its visitor sorts. Values, keys, paths and criteria are
/// never translatable.
fn listing_translatable(data: &Value) -> Vec<corlith_entity::TranslatableText> {
    use corlith_entity::config_translation::pointer;
    use corlith_listing::{MAX_DESCRIPTION_CHARS, MAX_LABEL_CHARS};
    let mut members = corlith_entity::Members::new(data);
    members.line("label", pointer(&["label"]), MAX_LABEL_CHARS);
    members.line(
        "description",
        pointer(&["description"]),
        MAX_DESCRIPTION_CHARS,
    );
    members.line(
        "empty_text",
        pointer(&["empty_text"]),
        MAX_DESCRIPTION_CHARS,
    );
    members.line("page.title", pointer(&["page", "title"]), MAX_LABEL_CHARS);
    members.line(
        "page.description",
        pointer(&["page", "description"]),
        MAX_DESCRIPTION_CHARS,
    );
    for (index, key) in members.named("/visitor_filters", "key") {
        let at = index.to_string();
        members.line(
            format!("visitor_filters.{key}.label"),
            pointer(&["visitor_filters", &at, "label"]),
            MAX_LABEL_CHARS,
        );
        for (choice, value) in
            members.named(&pointer(&["visitor_filters", &at, "choices"]), "value")
        {
            members.line(
                format!("visitor_filters.{key}.choices.{value}.label"),
                pointer(&[
                    "visitor_filters",
                    &at,
                    "choices",
                    &choice.to_string(),
                    "label",
                ]),
                MAX_LABEL_CHARS,
            );
        }
    }
    for (index, key) in members.named("/visitor_sorts", "key") {
        members.line(
            format!("visitor_sorts.{key}.label"),
            pointer(&["visitor_sorts", &index.to_string(), "label"]),
            MAX_LABEL_CHARS,
        );
    }
    members.finish()
}

impl ConfigSchema for ListingSchema {
    fn prefix(&self) -> &str {
        DOCUMENT_PREFIX
    }

    /// The subtypes a listing covers, and the term set of a term its criteria name by key.
    fn rename_subtype(
        &self,
        name: &str,
        data: &Value,
        rename: &corlith_entity::SubtypeRename,
    ) -> Option<(String, Value)> {
        let mut data = data.clone();
        let mut changed = false;
        if rename.entity_type.as_str() == crate::terms::TERM {
            corlith_listing::definition::each_compared(&mut data, &mut |_, _, text| {
                let renamed = corlith_core::KeyName::parse(text)
                    .and_then(|name| name.renamed(&rename.from, &rename.to));
                if let Some(renamed) = renamed {
                    *text = renamed.to_string();
                    changed = true;
                }
            });
        }
        if data.get("entity_type").and_then(Value::as_str) == Some(rename.entity_type.as_str())
            && let Some(renamed) = rename.in_list_at(&data, "subtypes")
        {
            data = renamed;
            changed = true;
        }
        changed.then(|| (name.to_owned(), data))
    }

    fn translatable(&self, _name: &str, data: &Value) -> Vec<corlith_entity::TranslatableText> {
        listing_translatable(data)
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

/// The listing that the breadcrumbs of a `subtype` item's page name, if one says so
/// (`page.breadcrumbs`): the first by name whose page needs nothing from its address and that
/// lists that content type.
pub async fn breadcrumb_of(ctx: &AppContext, subtype: &str) -> Result<Option<Listing>> {
    Ok(stored(ctx).await?.into_iter().find(|listing| {
        listing.entity_type.as_str() == crate::CONTENT
            && listing.page.as_ref().is_some_and(|page| page.breadcrumbs)
            && !listing
                .parameter
                .as_ref()
                .is_some_and(AddressParameter::required)
            && (listing.subtypes.is_empty()
                || listing.subtypes.iter().any(|one| one.as_str() == subtype))
    }))
}

/// What a page path is checked against: how the site cleans paths, and the database to read
/// aliases and redirects (of every language slot) from (the gate's, during an import).
struct PathRules {
    transliterate: bool,
    db: corlith_db::Db,
}

impl PathRules {
    /// The site's rules as stored now.
    async fn site(ctx: &AppContext) -> Result<Self> {
        Ok(Self {
            transliterate: ctx.paths.settings().await?.transliterate,
            db: ctx.db.clone(),
        })
    }
}

/// The paths `listing`'s page claims ([`corlith_paths::store::Claim`]), if it has a page.
pub fn claim_of(listing: &Listing) -> Option<corlith_paths::store::Claim> {
    listing
        .page
        .as_ref()
        .map(|page| corlith_paths::store::Claim {
            path: page.path.clone(),
            parameter: listing.parameter.is_some(),
            feed: page.feed != Feed::None,
            below: false,
        })
}

/// Why `listing`'s page path cannot be its own, if it cannot: it must be an alias-like path as
/// stored (cleaned, canonical, no reserved prefix), and the paths it claims ([`claim_of`])
/// may hold no alias or redirect in any language nor overlap another listing in `listings`.
async fn path_problems(
    ctx: &AppContext,
    rules: &PathRules,
    listing: &Listing,
    listings: &[Listing],
) -> Result<Vec<Text>> {
    let Some(claim) = claim_of(listing) else {
        return Ok(Vec::new());
    };
    let path = claim.path.as_str();
    let cleaned = match corlith_paths::slug::clean_alias(path, rules.transliterate) {
        Ok(cleaned) => cleaned,
        Err(error) => return Ok(vec![error.message().into()]),
    };
    let mut problems = Vec::new();
    if cleaned != path {
        problems.push(msg!("kernel-listings-write-it-as", path = cleaned).into());
        return Ok(problems);
    }
    if let Some(prefix) = ctx.paths.reserved().reserved_by(path) {
        problems.push(msg!("kernel-listings-reserved-prefix", prefix = prefix).into());
        return Ok(problems);
    }
    problems.extend(
        corlith_paths::PathStore::new(rules.db.clone())
            .claim_problems(&claim)
            .await?,
    );
    let overlaps = listings
        .iter()
        .filter(|other| other.name != listing.name)
        .filter_map(claim_of)
        .any(|other| other.overlaps(&claim));
    if overlaps {
        problems.push(corlith_paths::store::overlaps_a_listing());
    }
    Ok(problems)
}

/// The stored subtypes `listing` is checked against and reads its fields from: those of its own
/// type, and where it looks through references, those of every type a listing may look at.
pub async fn looked_at(ctx: &AppContext, listing: &Listing) -> Result<Vec<Subtype>> {
    let mut subtypes = ctx.subtypes.list(&listing.entity_type).await?;
    if looks_through(listing) {
        for entity_type in LISTED_TYPES {
            if entity_type != listing.entity_type.as_str() {
                subtypes.extend(ctx.subtypes.list(&Identifier::new(entity_type)?).await?);
            }
        }
    }
    Ok(subtypes)
}

/// Whether what `listing` shows may depend on items its own name through a reference field.
fn looks_through(listing: &Listing) -> bool {
    listing.groups.is_some() || !listing.followed().is_empty()
}

/// The problems of `listing` on this site: its own checks, against its subtypes (stored), the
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
    let subtypes = looked_at(ctx, listing).await?;
    for (key, messages) in listing.problems_against(&subtypes).iter() {
        for message in messages {
            if !errors.get(key).contains(message) {
                errors.add(key, message.clone());
            }
        }
    }
    if let Some(name) = listing.show.presentation() {
        for subtype in subtypes.iter().filter(|subtype| {
            subtype.entity_type == listing.entity_type && listing.subtypes.contains(&subtype.name)
        }) {
            match ctx.display.presentation(subtype, name).await {
                Ok(_) => {}
                Err(Error::NotFound(_)) => {
                    errors.add(
                        "show.presentation",
                        msg!(
                            "kernel-listings-no-presentation",
                            subtype = subtype.name.as_str(),
                            presentation = name
                        ),
                    );
                }
                Err(error) => return Err(error),
            }
        }
    }
    if listing.page.is_some() {
        let rules = PathRules::site(ctx).await?;
        for problem in path_problems(ctx, &rules, listing, listings).await? {
            errors.add("page.path", problem);
        }
    }
    Ok(errors)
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
    save_in(ctx, actor, listing, create, None).await
}

/// [`save`] of a listing changed from `base`, the stored listing as the caller read it: refused as a
/// conflict when it is no longer that under the gate's lock, so a change of one member cannot undo
/// another's.
pub(crate) async fn save_over(
    ctx: &AppContext,
    actor: &Actor,
    base: &Listing,
    listing: Listing,
) -> Result<Listing> {
    save_in(ctx, actor, listing, false, Some(base)).await
}

/// Refused unless the document `stored` of listing `base` still reads as `base`: compared as
/// listings, not as text, since a document may leave out what its reading defaults.
fn unchanged(base: &Listing, stored: &Value) -> Result<()> {
    match parse(&base.document_name(), stored) {
        Ok(now) if now == *base => Ok(()),
        _ => Err(Error::conflict(
            Text::from(msg!("kernel-listings-changed")).current(),
        )),
    }
}

async fn save_in(
    ctx: &AppContext,
    actor: &Actor,
    listing: Listing,
    create: bool,
    base: Option<&Listing>,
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
        (Some(_), true) => return Err(Error::invalid("name", msg!("kernel-listings-name-used"))),
        (None, false) => return Err(Error::not_found("listing")),
        _ => {}
    }
    if let (Some(base), Some(before)) = (base, &before) {
        unchanged(base, before)?;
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
            msg!("kernel-listings-too-many", max = MAX_LISTINGS),
        ));
    }
    // Its paths, claimed under the paths' write lock: checked again there against the stored
    // aliases, redirects and the other listings' claims, so nothing written meanwhile slips in
    // (fifteenth review F7).
    let overlaps = claim_of(&listing).is_some_and(|claim| {
        others
            .iter()
            .filter_map(claim_of)
            .any(|other| other.overlaps(&claim))
    });
    if overlaps {
        return Err(Error::invalid(
            "page.path",
            corlith_paths::store::overlaps_a_listing(),
        ));
    }
    let mut tx = lock.db().begin_write().await?;
    corlith_paths::store::claim_paths(&mut tx, &name, claim_of(&listing).as_ref()).await?;
    tx.commit().await?;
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
    let name = Identifier::new(name).map_err(|_| Error::not_found("listing"))?;
    delete_in(ctx, actor, &name, None).await
}

/// [`delete`] of `base`, a stored listing as the caller read it: a conflict when it is no longer
/// that under the gate's lock.
pub(crate) async fn delete_over(ctx: &AppContext, actor: &Actor, base: &Listing) -> Result<()> {
    delete_in(ctx, actor, &base.name, Some(base)).await
}

async fn delete_in(
    ctx: &AppContext,
    actor: &Actor,
    name: &Identifier,
    base: Option<&Listing>,
) -> Result<()> {
    let document = Listing::document(name.as_str());
    let lock = ctx.governance.lock().await?;
    lock.require(actor, LISTINGS_ADMINISTER).await?;
    let config = ctx.config.on(lock.db());
    let Some(before) = config.get(&document).await? else {
        return Err(Error::not_found("listing"));
    };
    if let Some(base) = base {
        unchanged(base, &before)?;
    }
    let summary = json!({ "before": before });
    let summary =
        crate::language::configuration::recorded_with(&config, &document, summary).await?;
    config.delete(&document).await?;
    drop(config);
    let mut tx = lock.db().begin_write().await?;
    corlith_paths::store::claim_paths(&mut tx, &document, None).await?;
    tx.commit().await?;
    lock.record(
        actor,
        LISTING_DELETE,
        AuditTarget::config(&document),
        summary,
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

/// A configuration import's listings, checked against the subtypes they cover, the
/// presentations they name, and the site's paths (no two listings overlap, and no alias,
/// redirect or reserved prefix is at a path one claims). `documents` is what the store will
/// hold after the import (`config_transfer::staged`, fifteenth review F14): every listing that
/// will be stored is checked against the subtypes that will be (a structure-only import that
/// removes a field a stored listing uses is refused), and the listings that change against
/// the paths.
pub(crate) async fn check_import(
    ctx: &AppContext,
    db: &corlith_db::Db,
    documents: &BTreeMap<String, Value>,
    stored: &BTreeMap<String, Value>,
) -> Result<()> {
    let mut errors = ValidationErrors::new();
    // The paths settings the import leaves (its own, else the stored ones), and the aliases
    // and redirects read on the gate's connection.
    let document = |name: &str| documents.get(name).or_else(|| stored.get(name));
    let rules = PathRules {
        transliterate: document(corlith_paths::config::SETTINGS_DOCUMENT)
            .and_then(|value| {
                serde_json::from_value::<corlith_paths::PathSettings>(value.clone()).ok()
            })
            .unwrap_or_default()
            .transliterate,
        db: db.clone(),
    };
    let imported: Vec<Listing> = documents
        .iter()
        .filter(|(name, _)| name.starts_with(DOCUMENT_PREFIX))
        // Malformed documents are refused by the schema with their own message.
        .filter_map(|(name, data)| parse(name, data).ok())
        .collect();
    // Every subtype a listing may cover or look at, as it will be stored.
    let mut all: BTreeMap<&str, Subtype> = BTreeMap::new();
    for (document, data) in stored.iter().chain(documents) {
        let is_one = LISTED_TYPES
            .iter()
            .any(|entity_type| document.starts_with(&format!("subtype.{entity_type}.")));
        if is_one && let Ok(subtype) = serde_json::from_value::<Subtype>(data.clone()) {
            all.insert(document, subtype);
        }
    }
    let all: Vec<Subtype> = all.into_values().collect();
    for listing in &imported {
        let name = listing.document_name();
        let mut problems = alone(listing);
        problems = merge(problems, listing.problems_against(&all));
        if let Some(presentation) = listing.show.presentation()
            && !matches!(
                presentation,
                corlith_display::FULL | corlith_display::SUMMARY
            )
        {
            for subtype in all.iter().filter(|subtype| {
                subtype.entity_type == listing.entity_type
                    && listing.subtypes.contains(&subtype.name)
            }) {
                let document = Presentation::document(
                    subtype.entity_type.as_str(),
                    subtype.name.as_str(),
                    presentation,
                );
                if !documents.contains_key(&document) && !stored.contains_key(&document) {
                    problems.add(
                        "show.presentation",
                        msg!(
                            "kernel-listings-no-presentation",
                            subtype = subtype.name.as_str(),
                            presentation = presentation
                        ),
                    );
                }
            }
        }
        // A listing kept as stored keeps its page (what it shadows `db check-paths` reports).
        if stored.get(&name) != documents.get(&name) {
            for problem in path_problems(ctx, &rules, listing, &imported).await? {
                problems.add("page.path", problem);
            }
        }
        for (key, messages) in problems.iter() {
            for message in messages {
                errors.add(
                    name.clone(),
                    msg!("kernel-problem-at", key = key, problem = message.current()),
                );
            }
        }
    }
    if imported.len() > MAX_LISTINGS {
        errors.add(
            DOCUMENT_PREFIX.trim_end_matches('.'),
            msg!("kernel-listings-too-many", max = MAX_LISTINGS),
        );
    }
    errors
        .into_result()
        .map_err(crate::config_transfer::on_archive)
}

/// Under the caller's lock: the paths' claims made to match the listings (and the languages'
/// URL prefixes) stored now (`checked`:
/// each refused like a save's, rolling the caller's change back — an import; otherwise
/// adopted as they are — the listings stored before claims existed, at startup).
pub(crate) async fn sync_claims(
    db: &corlith_db::Db,
    config: &corlith_entity::ConfigStore,
    checked: bool,
) -> Result<()> {
    let claims: Vec<(String, corlith_paths::store::Claim)> = config
        .list(DOCUMENT_PREFIX)
        .await?
        .iter()
        .filter_map(|(document, data)| parse(document, data).ok())
        .filter_map(|listing| Some((listing.document_name(), claim_of(&listing)?)))
        .collect();
    let mut tx = db.begin_write().await?;
    let left_out =
        corlith_paths::store::replace_claims(&mut tx, DOCUMENT_PREFIX, &claims, checked).await?;
    tx.commit().await?;
    // The languages' URL prefixes are claims too (twentieth review L5).
    crate::language::sync_stored_claims(db, config, checked).await?;
    if !left_out.is_empty() {
        tracing::warn!(
            listings = %left_out.join(", "),
            "listings share a page path; only the first claims it (run `corlith db check-paths`)"
        );
    }
    Ok(())
}

/// At startup: the paths' claims adopted from the stored listings (those saved before claims
/// existed included), under the gate's lock.
pub(crate) async fn adopt_claims(ctx: &AppContext) -> Result<()> {
    let lock = ctx.governance.lock().await?;
    sync_claims(&lock.db(), &ctx.config.on(lock.db()), false).await?;
    lock.release().await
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
    pub name: Identifier,
    /// The listing's page path.
    pub path: String,
    pub rest: Rest,
}

impl Routed {
    /// The internal address the request is re-dispatched to.
    pub fn internal(&self) -> String {
        match &self.rest {
            Rest::Page => format!("{INTERNAL_PREFIX}{}", self.name),
            // Encoded: a decoded segment such as `<` or `?` would not parse as an address, or
            // would become its query (fifteenth review F12).
            Rest::Value(value) => format!(
                "{INTERNAL_PREFIX}{}/{}",
                self.name,
                corlith_paths::encode(value)
            ),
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
    pub listing: Identifier,
    pub path: String,
    pub language: String,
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
                        language: alias.language.clone(),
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
                        language: redirect.language.clone(),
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

/// The addresses of `items` (of `entity_type`) in language `code` for `principal`, prefixed,
/// as [`crate::language::translation::addresses_for`] builds them (the alias in that language
/// only when `principal` may view that translation, else the original's, else the internal
/// path: `/content/<id>`, `/term/<id>`); nothing for a type without public pages.
pub async fn addresses(
    ctx: &AppContext,
    principal: &Principal,
    entity_type: &str,
    ids: &[Uuid],
    code: &str,
) -> Result<Map<String, Value>> {
    let languages = ctx.languages.settings().await?;
    let paths: Vec<(Uuid, String)> =
        crate::language::translation::addresses_for(ctx, principal, entity_type, ids, code)
            .await?
            .into_iter()
            .collect();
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

/// A listing ready to run: its subtypes, their fields, what is withdrawn and whether it can
/// run at all.
#[derive(Debug, Clone)]
pub struct Prepared {
    /// The definition with the visitor filters and sorts withdrawn that use a field a viewer
    /// could be refused.
    pub listing: Listing,
    /// Its subtypes that exist.
    pub subtypes: Vec<Subtype>,
    pub fields: FieldMap,
    /// Why it shows nothing, if it does not run.
    pub unavailable: Option<Text>,
    /// Whether access hooks decide on its items (rows are then checked one by one).
    pub checked: bool,
}

/// `listing` prepared for running (see the module documentation on field access).
pub async fn prepare(ctx: &AppContext, listing: &Listing) -> Result<Prepared> {
    let mut subtypes = Vec::new();
    for name in &listing.subtypes {
        match ctx.subtypes.get(&listing.entity_type, name).await {
            Ok(subtype) => subtypes.push(subtype),
            Err(Error::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
    }
    let mut prepared = Prepared {
        listing: listing.clone(),
        subtypes: Vec::new(),
        fields: FieldMap::default(),
        unavailable: None,
        checked: false,
    };
    if subtypes.is_empty() || !listed(listing.entity_type.as_str()) {
        prepared.unavailable = Some(msg!("kernel-listings-types-gone").into());
        return Ok(prepared);
    }
    let all = if looks_through(listing) {
        looked_at(ctx, listing).await?
    } else {
        Vec::new()
    };
    let fields = match FieldMap::among(&subtypes, &all) {
        Ok(fields) => fields,
        Err(problem) => {
            prepared.unavailable = Some(problem);
            return Ok(prepared);
        }
    };
    // A type its references lead to may have changed without anybody looking at this listing.
    if !all.is_empty()
        && let Some(problem) = listing
            .problems_against(&all)
            .iter()
            .find_map(|(_, problems)| problems.first().cloned())
    {
        prepared.unavailable = Some(problem);
    }
    // Field access: subtypes some viewer may be refused fields of.
    let hooked: BTreeSet<Identifier> = subtypes
        .iter()
        .filter(|subtype| ctx.display.field_access_hooked(subtype))
        .map(|subtype| subtype.name.clone())
        .collect();
    // The same of the items its reference fields name.
    let mut hooked_there: BTreeSet<(Identifier, Identifier)> = BTreeSet::new();
    for through in listing.followed() {
        let target = fields.target(&through);
        for subtype in target.into_iter().flat_map(|target| &target.subtypes) {
            if ctx.display.field_access_hooked(subtype) {
                hooked_there.insert((through.clone(), subtype.name.clone()));
            }
        }
    }
    let hidable = |used: &Used| match &used.through {
        None => fields
            .holders(&used.field)
            .iter()
            .any(|holder| hooked.contains(holder)),
        Some(through) => fields
            .target(through)
            .map_or(&[][..], |target| target.holders(&used.field))
            .iter()
            .any(|holder| hooked_there.contains(&(through.clone(), holder.clone()))),
    };
    if listing.fixed_fields().iter().any(hidable) {
        prepared.unavailable = Some(msg!("kernel-listings-fields-hidden").into());
    }
    prepared
        .listing
        .visitor_filters
        .retain(|filter| !filter.fields().any(|used| hidable(&used)));
    prepared.listing.visitor_sorts.retain(|choice| {
        !choice
            .sort
            .iter()
            .flat_map(SortSpec::fields)
            .any(|used| hidable(&used))
    });
    // Access hooks: while any may decide, the database restriction is not the whole decision.
    prepared.checked = ctx.entity_access.decided_one_by_one(
        &listing.entity_type,
        subtypes.iter().map(|subtype| &subtype.name),
    );
    prepared.subtypes = subtypes;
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
    /// Where the page starts: a continuation an earlier page of this run gave ([`resume`]).
    /// `None` starts at the page `input` names while no access hook decides, else at the first.
    pub after: Option<Continuation>,
}

/// Where a page of a listing's results starts: its number and the position, in the listing's
/// database query, of its first row. Sealed when it leaves the server ([`seal`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Continuation {
    pub page: u64,
    pub position: u64,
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
    /// Whether a later page has (or, while access hooks decide, may have) results.
    pub more: bool,
    /// Where the next page starts, when there is one.
    pub next: Option<Continuation>,
    /// Whether every item its references may lead to was looked at: past
    /// [`MAX_REACHED`](crate::access::MAX_REACHED) of one kind, decided on one by one, the rest
    /// count as not referenced.
    pub reached: bool,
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

/// What "within the last N days" counts from: the kernel's clock ([`AppContext::clock`]),
/// rounded down to the minute for a listing relative to now, so its results change with time
/// alone only on a minute's boundary; whatever is cached from them is declared valid until the
/// next one ([`corlith_cache::valid_until`]: the page, piece or feed showing them is not kept
/// past it).
fn counted_from(ctx: &AppContext, listing: &Listing) -> DateTime<Utc> {
    let now = ctx.clock.now();
    if !listing.relative_to_now() {
        return now;
    }
    let minute = now.duration_trunc(TimeDelta::minutes(1)).unwrap_or(now);
    corlith_cache::valid_until(minute + TimeDelta::minutes(1));
    minute
}

/// The terms the criteria of `items` name by their key, added to `names`.
fn terms_named(items: &[Criterion], names: &mut BTreeSet<crate::keys::Reference>) {
    for item in items {
        match item {
            Criterion::Condition {
                on: On::Field,
                value,
                ..
            } => names.extend(
                corlith_listing::definition::each_value(value)
                    .filter_map(corlith_listing::compile::named_term)
                    .map(|name| (crate::terms::TERM, name)),
            ),
            Criterion::Condition { .. } => {}
            Criterion::Group { items, .. } => terms_named(items, names),
        }
    }
}

/// `items` with every term named by its key as the id `ids` has for it. A condition left without
/// the term it compares with selects nothing, whatever it asks of it: "not this term" would
/// otherwise select everything, and the items of a hidden term with it.
fn with_terms(
    items: Vec<Criterion>,
    fields: &FieldMap,
    ids: &BTreeMap<crate::keys::Reference, Uuid>,
) -> Vec<Criterion> {
    let id_of = |value: Value| match corlith_listing::compile::named_term(&value) {
        Some(name) => ids
            .get(&(crate::terms::TERM, name))
            .map(|id| Value::String(id.hyphenated().to_string())),
        None => Some(value),
    };
    items
        .into_iter()
        .map(|item| match item {
            Criterion::Condition {
                through,
                on: On::Field,
                field: Some(field),
                op,
                value,
                quantifier,
            } if fields.kind_at(through.as_ref(), &field)
                == Some(corlith_entity::FieldKind::Reference) =>
            {
                let found = match value {
                    Value::Array(values) => {
                        let had = values.len();
                        let left: Vec<Value> = values.into_iter().filter_map(id_of).collect();
                        (had == 0 || !left.is_empty()).then_some(Value::Array(left))
                    }
                    one => id_of(one),
                };
                match found {
                    Some(value) => Criterion::Condition {
                        through,
                        on: On::Field,
                        field: Some(field),
                        op,
                        value,
                        quantifier,
                    },
                    None => Criterion::Condition {
                        // Nobody's items: there is no such account.
                        through: None,
                        on: On::Author,
                        field: None,
                        op: Op::Eq,
                        value: Value::String(Uuid::nil().hyphenated().to_string()),
                        quantifier,
                    },
                }
            }
            Criterion::Group { matching, items } => Criterion::Group {
                matching,
                items: with_terms(items, fields, ids),
            },
            other => other,
        })
        .collect()
}

/// `prepared` with the terms its criteria name by key looked up as `principal` may view them: one
/// that is not there and one the viewer may not see are one answer.
async fn terms_by_id<'a>(
    ctx: &AppContext,
    principal: &Principal,
    prepared: &'a Prepared,
) -> Result<std::borrow::Cow<'a, Prepared>> {
    let mut names = BTreeSet::new();
    terms_named(&prepared.listing.criteria.items, &mut names);
    if names.is_empty() {
        return Ok(std::borrow::Cow::Borrowed(prepared));
    }
    let ids = crate::keys::seen(ctx, crate::keys::Viewer::Of(principal), &names)
        .await?
        .into_iter()
        .map(|(name, term)| (name, term.id))
        .collect();
    let mut found = prepared.clone();
    let items = std::mem::take(&mut found.listing.criteria.items);
    found.listing.criteria.items = with_terms(items, &prepared.fields, &ids);
    Ok(std::borrow::Cow::Owned(found))
}

/// The query of `prepared` for `principal` (before access restrictions, which
/// `EntityAccess::query` adds), unpaged.
fn query(
    ctx: &AppContext,
    prepared: &Prepared,
    principal: &Principal,
    request: &Request<'_>,
    code: &str,
    site_language: &str,
) -> Result<EntityQuery> {
    let listing = &prepared.listing;
    let cx = Context {
        now: counted_from(ctx, listing),
        viewer: principal.user_id(),
        language: code,
        site_language,
    };
    let invalid = |problem: corlith_core::Text| Error::invalid("listing", problem);
    let mut query = EntityQuery::new(listing.entity_type.clone())
        .subtypes(prepared.subtypes.iter().map(|subtype| subtype.name.clone()))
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
    corlith_listing::compile::ordered(query, request.input.sorts(listing), &prepared.fields)
        .map_err(invalid)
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
    let input = visible_references(ctx, principal, prepared, request.input).await?;
    let request = Request {
        input: &input,
        ..*request
    };
    let named = Box::pin(terms_by_id(ctx, principal, prepared)).await?;
    let mut query = query(ctx, &named, principal, &request, &code, &settings.default)?.limit(1);
    ctx.entity_access.reach(principal, &mut query, None).await?;
    Ok(Some(ctx.entity_access.query(principal, query).await?.total))
}

async fn language(
    ctx: &AppContext,
    wanted: Option<&str>,
) -> Result<(String, crate::language::LanguageSettings)> {
    let (code, settings) = crate::language::translation::now(ctx).await?;
    Ok((wanted.map_or(code, str::to_owned), settings))
}

/// The most rows one request checks one by one for pages of `size` (see the module
/// documentation): four pages' worth and the row after them, at most [`MAX_SCANNED`].
pub fn scan_budget(size: u32) -> usize {
    (usize::try_from(size)
        .unwrap_or(usize::MAX)
        .saturating_add(1))
    .saturating_mul(4)
    .min(MAX_SCANNED)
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
    let page = match request.after {
        Some(after) => after.page,
        // While access hooks decide, a page is reached only from the one before it.
        None if prepared.checked => 0,
        None => request.input.page,
    }
    .min(MAX_PAGES - 1);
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
    let input = visible_references(ctx, principal, prepared, request.input).await?;
    let named = Box::pin(terms_by_id(ctx, principal, prepared)).await?;
    let mut query = query(
        ctx,
        &named,
        principal,
        &Request {
            input: &input,
            ..*request
        },
        &code,
        &settings.default,
    )?;
    results.reached = ctx.entity_access.reach(principal, &mut query, None).await?;
    if !prepared.checked {
        let offset = page * u64::from(size);
        let found = ctx
            .entity_access
            .query(principal, query.limit(size).offset(offset))
            .await?;
        results.total = Some(found.total);
        results.more = offset + (found.items.len() as u64) < found.total && page + 1 < MAX_PAGES;
        results.next = results.more.then(|| Continuation {
            page: page + 1,
            position: offset + u64::from(size),
        });
        results.items = visible(ctx, principal, &found.items, &code).await?;
        return Ok(results);
    }
    // Access hooks decide: rows one by one from where the page starts, within the budget.
    let budget = scan_budget(size);
    let wanted = usize::try_from(size)
        .unwrap_or(usize::MAX)
        .saturating_add(1);
    let from = request.after.map_or(0, |after| after.position);
    let Scanned {
        mut shown,
        position,
        exhausted,
    } = scan(ctx, principal, &query, &code, from, wanted, budget).await?;
    let last = page + 1 < MAX_PAGES;
    results.next = match shown.get(size as usize) {
        // A row of the next page was seen: it starts there.
        Some((at, _)) if last => Some(Continuation {
            page: page + 1,
            position: *at,
        }),
        // The budget ran out first: the next page goes on from the last row read.
        None if !exhausted && last => Some(Continuation {
            page: page + 1,
            position,
        }),
        _ => None,
    };
    results.more = results.next.is_some();
    shown.truncate(size as usize);
    results.items = shown.into_iter().map(|(_, item)| item).collect();
    Ok(results)
}

/// Rows of a query looked at one by one ([`scan`]).
struct Scanned {
    /// Those the viewer may view, each with its position.
    shown: Vec<(u64, Entity)>,
    /// The position after the last row read.
    position: u64,
    /// Whether that was the last row there is.
    exhausted: bool,
}

/// The rows of `query` from `position` on that `principal` may view, in language `code`, each
/// decided on by itself: until `wanted` are found or `budget` are looked at.
async fn scan(
    ctx: &AppContext,
    principal: &Principal,
    query: &EntityQuery,
    code: &str,
    mut position: u64,
    wanted: usize,
    budget: usize,
) -> Result<Scanned> {
    let mut shown: Vec<(u64, Entity)> = Vec::new();
    let mut scanned = 0usize;
    let mut exhausted = false;
    while shown.len() < wanted && scanned < budget {
        let batch = (budget - scanned)
            .min(wanted - shown.len())
            .min(corlith_entity::MAX_LIMIT as usize);
        let batch = u32::try_from(batch).unwrap_or(corlith_entity::MAX_LIMIT);
        let found = ctx
            .entity_access
            .query(principal, query.clone().limit(batch).offset(position))
            .await?;
        let read = found.items.len();
        for (index, item) in visible_at(ctx, principal, &found.items, code).await? {
            shown.push((position + index as u64, item));
        }
        scanned += read;
        position += read as u64;
        if read < batch as usize || position >= found.total {
            exhausted = true;
            break;
        }
    }
    Ok(Scanned {
        shown,
        position,
        exhausted,
    })
}

/// `input` with the ids its visitor filters on references hold cut to the items `principal`
/// may view (fifteenth review F13): which visible items name a hidden one is not told — a
/// hidden item's id matches nothing, as an unknown id does, like the term address parameter.
async fn visible_references(
    ctx: &AppContext,
    principal: &Principal,
    prepared: &Prepared,
    input: &VisitorInput,
) -> Result<VisitorInput> {
    let mut input = input.clone();
    for chosen in &mut input.filters {
        let reference = prepared
            .listing
            .visitor_filters
            .get(chosen.index)
            .and_then(|filter| Some((filter.through.as_ref(), filter.field.as_ref()?)))
            .is_some_and(|(through, field)| {
                prepared.fields.kind_at(through, field)
                    == Some(corlith_entity::FieldKind::Reference)
            });
        if !reference {
            continue;
        }
        let ids: Vec<&str> = match &chosen.value {
            Value::String(id) => vec![id.as_str()],
            Value::Array(ids) => ids.iter().filter_map(Value::as_str).collect(),
            _ => continue,
        };
        let mut kept = Vec::new();
        for id in ids {
            if let Ok(id) = Uuid::try_parse(id)
                && referable(ctx, principal, id).await?
            {
                kept.push(Value::String(id.hyphenated().to_string()));
            }
        }
        // Nothing left: an id no item has, so the filter matches nothing.
        let nothing = || Value::String(Uuid::nil().hyphenated().to_string());
        chosen.value = match &chosen.value {
            Value::Array(_) if kept.is_empty() => Value::Array(vec![nothing()]),
            Value::Array(_) => Value::Array(kept),
            _ => kept.into_iter().next().unwrap_or_else(nothing),
        };
    }
    Ok(input)
}

/// Whether `principal` may view item `id` (its own page's decision); `false` for no such item.
async fn referable(ctx: &AppContext, principal: &Principal, id: Uuid) -> Result<bool> {
    match ctx.entities.get_raw(id).await {
        Ok(stored) => Ok(
            crate::language::translation::shown(ctx, principal, &stored, None)
                .await?
                .is_some(),
        ),
        Err(Error::NotFound(_)) => Ok(false),
        Err(error) => Err(error),
    }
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
    Ok(visible_at(ctx, principal, rows, code)
        .await?
        .into_iter()
        .map(|(_, item)| item)
        .collect())
}

/// [`visible`], each with its index in `rows`.
async fn visible_at(
    ctx: &AppContext,
    principal: &Principal,
    rows: &[Entity],
    code: &str,
) -> Result<Vec<(usize, Entity)>> {
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let stored = ctx.entities.get_many_raw(&ids).await?;
    let mut versions =
        crate::language::translation::shown_all(ctx, principal, &stored, Some(code)).await?;
    Ok(ids
        .into_iter()
        .enumerate()
        .filter_map(|(index, id)| Some((index, versions.remove(&id)?)))
        .collect())
}

// ---------------------------------------------------------------------------------------
// Continuations
// ---------------------------------------------------------------------------------------

/// The label of the key continuations are sealed with.
const CONTINUATION_LABEL: &[u8] = b"corlith-listing-continuation-v1";
/// The prefix of a sealed continuation (the format's version).
const CONTINUATION_PREFIX: &str = "l1.";
/// Longest sealed continuation read (anything longer is not one).
const MAX_CONTINUATION: usize = 256;
/// Key/value namespace and key of the continuations' site key.
pub(crate) const KEY_NAMESPACE: &str = "listings";
pub(crate) const KEY_NAME: &str = "continuation_key";

/// The site's key of continuations (`governance::site_key`: made once, never replaced
/// implicitly).
async fn continuation_key(ctx: &AppContext) -> Result<corlith_auth::SealingKey> {
    crate::governance::site_key(
        ctx,
        KEY_NAMESPACE,
        KEY_NAME,
        corlith_auth::SealingKey::from_hex,
        corlith_auth::SealingKey::generate,
        corlith_auth::SealingKey::to_hex,
    )
    .await
}

/// What a continuation is bound to: the listing, the visitor's input (`input`, canonical, its
/// page left out), the address parameter, the language and the viewer.
fn continuation_scope(
    prepared: &Prepared,
    principal: &Principal,
    input: &str,
    parameter: Option<Uuid>,
    code: &str,
) -> Vec<u8> {
    let mut scope = b"corlith-listing-v1\0".to_vec();
    for part in [
        prepared.listing.name.as_str(),
        input,
        &parameter.map(|id| id.to_string()).unwrap_or_default(),
        code,
        &principal
            .user_id()
            .map(|id| id.to_string())
            .unwrap_or_default(),
    ] {
        scope.extend_from_slice(part.as_bytes());
        scope.push(0);
    }
    scope
}

/// `next`, sealed for the request that gave it (see [`continuation_scope`]): what the page
/// links to as its next page, or the web API's `next_cursor`.
pub async fn seal(
    ctx: &AppContext,
    principal: &Principal,
    prepared: &Prepared,
    request: &Request<'_>,
    input: &str,
    next: Continuation,
) -> Result<String> {
    let (code, _) = language(ctx, request.language).await?;
    let scope = continuation_scope(prepared, principal, input, request.parameter, &code);
    let plain = serde_json::to_vec(&next).map_err(Error::internal)?;
    let sealed = continuation_key(ctx)
        .await?
        .seal(CONTINUATION_LABEL, &scope, &plain)?;
    Ok(format!("{CONTINUATION_PREFIX}{}", hex::encode(sealed)))
}

/// The continuation `token` holds, when it is one [`seal`] made for this listing, input,
/// parameter, language and viewer; `None` for anything else (forged, changed, another
/// listing's or another viewer's), at the cost of one decryption.
pub async fn resume(
    ctx: &AppContext,
    principal: &Principal,
    prepared: &Prepared,
    request: &Request<'_>,
    input: &str,
    token: &str,
) -> Result<Option<Continuation>> {
    let Some(sealed) = token
        .strip_prefix(CONTINUATION_PREFIX)
        .filter(|hex| hex.len() <= MAX_CONTINUATION)
        .and_then(|text| hex::decode(text).ok())
    else {
        return Ok(None);
    };
    let (code, _) = language(ctx, request.language).await?;
    let scope = continuation_scope(prepared, principal, input, request.parameter, &code);
    Ok(continuation_key(ctx)
        .await?
        .open(CONTINUATION_LABEL, &scope, &sealed)
        .and_then(|plain| serde_json::from_slice::<Continuation>(&plain).ok())
        .filter(|after| after.page < MAX_PAGES))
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
        .and_then(|definition| definition.settings.get("target_subtypes"))
        .and_then(Value::as_array)
        .map(|sets| {
            sets.iter()
                .filter_map(|set| set.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if !sets.is_empty() && !sets.contains(&stored.subtype.to_string()) {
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

/// A table or list of `fields` of `subtype`: each through its type's default presenter.
pub(crate) fn fields_presentation(
    ctx: &AppContext,
    subtype: &Subtype,
    fields: &[Identifier],
    layout: Layout,
) -> Result<Presentation> {
    let registry = ctx.display.registry();
    let components: Vec<Component> = fields
        .iter()
        .filter_map(|name| {
            let definition = subtype.field(name.as_str())?;
            let presenter = registry.default_presenter(definition)?;
            Some(Component {
                field: name.clone(),
                presenter: Identifier::new(presenter.name()).ok()?,
                settings: Value::Object(Map::new()),
                label: match layout {
                    Layout::Table => LabelPlacement::None,
                    Layout::List => LabelPlacement::Beside,
                },
                section: None,
            })
        })
        .collect();
    let hidden = subtype
        .fields
        .iter()
        .map(|field| field.name.clone())
        .filter(|field| !fields.contains(field))
        .collect();
    Ok(Presentation {
        entity_type: subtype.entity_type.clone(),
        subtype: subtype.name.clone(),
        name: Identifier::new(FIELDS_PRESENTATION)?,
        label: "Listing".to_owned(),
        components,
        hidden,
        sections: Vec::new(),
        byline: true,
    })
}

/// `results` shown to `principal` as `prepared` says: through a presentation (its render tree,
/// with the viewer's field access) or as a table or list of chosen fields.
///
/// Entries show no live parts of their own (`crate::design::live`).
pub async fn show(
    ctx: &AppContext,
    principal: &Principal,
    prepared: &Prepared,
    results: &Results,
) -> Result<Shown> {
    crate::design::live::among_others(shown(ctx, principal, prepared, results)).await
}

async fn shown(
    ctx: &AppContext,
    principal: &Principal,
    prepared: &Prepared,
    results: &Results,
) -> Result<Shown> {
    let mut shown = Shown::default();
    let stored = crate::presented::stored(ctx, &results.items).await?;
    let columns = referenced::columns(ctx, principal, prepared, &results.items, &stored).await?;
    for item in &results.items {
        // Deleted since the listing read it.
        let Some(raw) = stored.get(&item.id) else {
            continue;
        };
        let Some(subtype) = prepared
            .subtypes
            .iter()
            .find(|subtype| subtype.name == item.subtype)
        else {
            continue;
        };
        let mut presented = match &prepared.listing.show {
            Show::Presentation { .. } => {
                let name = prepared
                    .listing
                    .show
                    .presentation()
                    .unwrap_or(corlith_display::SUMMARY);
                match crate::presented::present_as(ctx, principal, item, raw, subtype, name).await {
                    Err(Error::NotFound(_)) => {
                        crate::presented::present_as(
                            ctx,
                            principal,
                            item,
                            raw,
                            subtype,
                            corlith_display::SUMMARY,
                        )
                        .await?
                    }
                    other => other?,
                }
            }
            Show::Fields { fields, layout } => {
                let own: Vec<Identifier> = fields
                    .iter()
                    .filter_map(|field| match field {
                        ShownField::Own(field) => Some(field.clone()),
                        ShownField::Referenced(_) => None,
                    })
                    .collect();
                let presentation = fields_presentation(ctx, subtype, &own, *layout)?;
                crate::presented::present_through(ctx, principal, item, raw, subtype, &presentation)
                    .await?
            }
        };
        columns.add_to(&mut presented);
        shown.trees.insert(
            item.id.to_string(),
            serde_json::to_value(&presented.tree).map_err(Error::internal)?,
        );
        shown.media.add(presented.media);
        shown.items.push(presented.entity);
    }
    Ok(shown)
}

/// The tags of a listing's output: the listing, its subtypes and their lists, and the
/// authority tag (what decides who sees what).
pub fn tags(listing: &Listing, items: &[Entity]) -> Result<Vec<Tag>> {
    let mut tags = vec![
        Tag::config(&listing.document_name())?,
        crate::pages::authority_tag()?,
        Tag::entity_list(&listing.entity_type),
    ];
    if looks_through(listing) {
        for entity_type in LISTED_TYPES {
            tags.push(Tag::entity_list(&Identifier::new(entity_type)?));
        }
    }
    for subtype in &listing.subtypes {
        tags.push(Tag::config(&Subtype::config_name(
            &listing.entity_type,
            subtype,
        ))?);
    }
    for item in items {
        tags.push(Tag::entity(&listing.entity_type, item.id));
    }
    Ok(tags)
}

/// `listings` as a form offers them to choose from, `{ name, label }`: the label in the request's
/// language (configuration translation). A translated one has the listing's name in brackets,
/// since a translator may write anything there.
pub async fn offered(ctx: &AppContext, listings: Vec<Listing>) -> Vec<Value> {
    let mut choices = Vec::with_capacity(listings.len());
    for listing in listings {
        let (name, original) = (listing.name.clone(), listing.label.clone());
        let shown = ctx
            .config_translations
            .shown(&listing.document_name(), listing)
            .await;
        let label = if shown.label == original {
            original
        } else {
            format!("{} ({name})", shown.label)
        };
        choices.push(json!({ "name": name, "label": label }));
    }
    choices
}

/// How the frontend shows a listing's results and what a visitor may choose (the
/// `listing` page prop and the piece's `listing`), its text in `language`: the listing's own
/// labels, titles and empty text and the shown fields' labels translated by that language's
/// overlays (configuration translation).
pub async fn describe(
    ctx: &AppContext,
    prepared: &Prepared,
    language: &str,
    languages: &crate::language::LanguageSettings,
) -> Value {
    let listing = &ctx
        .config_translations
        .localized(
            Some(language),
            &format!("{DOCUMENT_PREFIX}{}", prepared.listing.name),
            prepared.listing.clone(),
        )
        .await;
    let labels = referenced::Labels::of(
        ctx,
        prepared,
        languages.translated(language).then_some(language),
    )
    .await;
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
                .map(|field| json!({ "name": field.name(), "label": labels.column(field) }))
                .collect::<Vec<_>>(),
        }),
    };
    let filters: Vec<Value> = listing
        .visitor_filters
        .iter()
        .map(|filter| {
            let input = match (
                filter.on,
                filter
                    .field
                    .as_ref()
                    .and_then(|f| prepared.fields.kind_at(filter.through.as_ref(), f)),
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
        "groups": groups::describe(prepared, &labels, path.as_deref()),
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
            after: None,
        };
        let results = run(ctx, &anonymous, &prepared, &request).await?;
        let ids: Vec<Uuid> = results.items.iter().map(|item| item.id).collect();
        let hrefs = addresses(ctx, &anonymous, listing.entity_type.as_str(), &ids, &code).await?;
        // Authors by their public cards, where the site shows bylines.
        let owners: Vec<Uuid> = results
            .items
            .iter()
            .filter_map(|item| item.owner_id)
            .collect();
        let authors = crate::cards::bylines(ctx, &owners).await?;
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
                    author: item
                        .owner_id
                        .and_then(|owner| authors.get(&owner))
                        .map(|byline| byline.name.clone()),
                })
            })
            .collect();
        let page_url = format!(
            "{}{}",
            ctx.paths.origin(),
            languages.localized_path(&code, &corlith_paths::encode(&page.path))
        );
        // The feed's title and description in its language (configuration translation).
        let shown = ctx
            .config_translations
            .localized(
                Some(&code),
                &format!("{DOCUMENT_PREFIX}{}", listing.name),
                listing.clone(),
            )
            .await;
        let shown_page = shown.page.as_ref().unwrap_or(&page);
        let channel = corlith_listing::feed::Channel {
            title: shown_page.title.clone(),
            description: shown_page.description.clone(),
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
    let mut tags = tags(&listing, &[])?;
    tags.extend(crate::cards::tags()?);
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
    pub name: Identifier,
    pub label: String,
    pub entity_type: Identifier,
    pub subtypes: Vec<Identifier>,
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
            subtypes: listing.subtypes.clone(),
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

    /// A listing that changed since it was read is neither written over nor deleted.
    #[corlith_db::test]
    async fn a_listing_is_changed_and_deleted_only_as_it_was_read(db: corlith_db::Db) {
        let app = crate::AppBuilder::testing(db).build().await.expect("built");
        let (ctx, by) = (app.context(), Actor::system());
        let made: Listing = serde_json::from_value(serde_json::json!({
            "name": "notes", "label": "Notes", "entity_type": "content",
            "subtypes": ["article"],
        }))
        .expect("a listing");
        let read = save(ctx, &by, made, true).await.expect("made");
        let labelled = |label: &str| Listing {
            label: label.to_owned(),
            ..read.clone()
        };
        let now = save_over(ctx, &by, &read, labelled("Theirs")).await;
        let now = now.expect("changed");
        let over = save_over(ctx, &by, &read, labelled("Mine")).await;
        assert!(matches!(over, Err(Error::Conflict(_))), "{over:?}");
        let gone = delete_over(ctx, &by, &read).await;
        assert!(matches!(gone, Err(Error::Conflict(_))), "{gone:?}");
        let stored = ctx.config.get(&now.document_name()).await.expect("read");
        assert_eq!(stored.expect("there")["label"], "Theirs");
        delete_over(ctx, &by, &now).await.expect("deleted");
        let stored = ctx.config.get(&now.document_name()).await.expect("read");
        assert_eq!(stored, None);
    }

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
            name: Identifier::new("news").expect("name"),
            path: "/news".to_owned(),
            rest,
        };
        assert_eq!(routed(Rest::Page).internal(), "/listing/news");
        assert_eq!(
            routed(Rest::Value("x".to_owned())).internal(),
            "/listing/news/x"
        );
        assert_eq!(
            routed(Rest::Value("<?#".to_owned())).internal(),
            "/listing/news/%3C%3F%23"
        );
        assert_eq!(routed(Rest::Feed).internal(), "/listing/news/feed");
    }

    #[test]
    fn documents_are_named_like_their_listing_and_cover_listed_types() {
        let data = json!({ "name": "news", "label": "News", "entity_type": "content", "subtypes": ["article"] });
        assert!(parse("listing.news", &data).is_ok());
        assert!(parse("listing.other", &data).is_err());
        assert!(parse("listing.news", &json!({ "name": "news" })).is_err());
        let schema = ListingSchema;
        assert_eq!(schema.prefix(), "listing.");
        assert!(schema.validate("listing.news", &data, None).is_empty());
        let media =
            json!({ "name": "m", "label": "M", "entity_type": "media", "subtypes": ["image"] });
        assert!(
            !schema
                .validate("listing.m", &media, None)
                .get("entity_type")
                .is_empty()
        );
        assert!(!schema.validate("listing.x", &data, None).get("").is_empty());
    }
}
