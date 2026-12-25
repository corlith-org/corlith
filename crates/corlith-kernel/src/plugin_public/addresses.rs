//! The addresses on the site that plugins' public pages answer at.
//!
//! A manifest proposes one per route (`mount = "/events/{slug}"`); an administrator may choose
//! another, or none, in the document [`DOCUMENT`]. A page is always reached at its plugin's own
//! address too (`/plugins/<id>/…`), which leads to the chosen one.
//!
//! **What the site has comes first.** Routes, listings, items' addresses and redirects are asked
//! before a plugin's page (`crate::paths`), so nothing a plugin declares can take a page over.
//! What a plugin's pages answer is claimed like a listing's
//! ([`corlith_paths::store::Claim`]), so no address is given to an item there afterwards. (A
//! claim covers the fixed part of an address and one segment below it. Below that, an item's
//! address may still be given, and then wins.)

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use corlith_core::{Error, Identifier, Result, ValidationErrors, msg};
use corlith_paths::Reserved;
use corlith_paths::store::{Claim, claim_paths, replace_claims};
use corlith_plugin::manifest::{Manifest, Method, Route, check_route_path, mount_for};
use corlith_plugin::{Capability, InstalledPlugin, Piece};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::context::AppContext;
use crate::governance::{Actor, Target, actions};
use crate::paths::PATHS_ADMINISTER;

/// The document of the chosen addresses.
pub const DOCUMENT: &str = "paths.plugins";
/// What the owners of the claims start with.
const OWNERS: &str = "plugin:";

/// The addresses administrators chose, by plugin and route path. An empty one: at the plugin's
/// own address only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chosen {
    #[serde(default)]
    pub plugins: BTreeMap<Identifier, BTreeMap<String, String>>,
}

impl Chosen {
    /// Problems with the document's shape. (That an address fits its route is checked where the
    /// route is known; one that does not is not used.)
    pub fn problems(&self) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        for (plugin, routes) in &self.plugins {
            for (route, mount) in routes {
                if !mount.is_empty() && !is_address(mount) {
                    errors.add(
                        format!("plugins.{plugin}.{route}"),
                        msg!("kernel-plugin-address-shape"),
                    );
                }
            }
        }
        errors
    }
}

fn is_placeholder(segment: &str) -> bool {
    segment.starts_with('{')
}

fn placeholders(path: &str) -> Vec<&str> {
    let mut found: Vec<&str> = path.split('/').filter(|s| is_placeholder(s)).collect();
    found.sort_unstable();
    found
}

/// `/` and a route path whose first segment is fixed.
fn is_address(mount: &str) -> bool {
    mount.strip_prefix('/').is_some_and(|path| {
        !path.is_empty() && !is_placeholder(path) && check_route_path(path).is_ok()
    })
}

/// The part of an address before its first placeholder.
fn fixed(mount: &str) -> &str {
    mount.find("/{").map_or(mount, |at| &mount[..at])
}

/// A public page of a plugin and where it answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mounted {
    pub plugin: Identifier,
    pub route: Route,
    /// `/events/{slug}`.
    pub mount: String,
}

impl Mounted {
    /// The path of the route (below the plugin's own address) that `path` asks for.
    fn asked(&self, path: &str) -> Option<String> {
        let pattern: Vec<&str> = self.mount.split('/').collect();
        let actual: Vec<&str> = path.split('/').collect();
        if pattern.len() != actual.len() {
            return None;
        }
        let mut values = BTreeMap::new();
        for (pattern, actual) in pattern.iter().zip(&actual) {
            if is_placeholder(pattern) {
                values.insert(*pattern, *actual);
            } else if pattern != actual {
                return None;
            }
        }
        let route: Option<Vec<&str>> = self
            .route
            .path
            .split('/')
            .map(|segment| {
                if is_placeholder(segment) {
                    values.get(segment).copied()
                } else {
                    Some(segment)
                }
            })
            .collect();
        let route = route?.join("/");
        self.route.matches(Method::Get, &route).then_some(route)
    }

    /// Where the route's `path` answers.
    fn address(&self, path: &str) -> Option<String> {
        if !self.route.matches(Method::Get, path) {
            return None;
        }
        let mut mount = self.mount.clone();
        for (name, value) in self.route.params(path) {
            mount = mount.replace(&format!("{{{name}}}"), &value);
        }
        Some(mount)
    }
}

/// The addresses in use.
#[derive(Debug, Default)]
pub struct Addresses {
    mounted: Vec<Mounted>,
}

/// `href` of a document at the plugin's own address.
pub(super) fn own(plugin: &Identifier, href: &str) -> String {
    if href.starts_with('/') {
        href.to_owned()
    } else {
        format!("{}{href}", mount_for(plugin))
    }
}

impl Addresses {
    /// What `manifests` propose and `chosen` changes. An address the site itself uses, one that
    /// does not fit its route and the second of two alike are left out.
    pub fn of<'a>(
        manifests: impl IntoIterator<Item = &'a Manifest>,
        chosen: &Chosen,
        reserved: &Reserved,
    ) -> Self {
        let mut mounted: Vec<Mounted> = Vec::new();
        let mut taken = BTreeSet::new();
        for manifest in manifests {
            let choices = chosen.plugins.get(&manifest.id);
            for route in pages(manifest) {
                let mount = choices
                    .and_then(|choices| choices.get(&route.path))
                    .or(route.mount.as_ref());
                let Some(mount) = mount.filter(|mount| !mount.is_empty()) else {
                    continue;
                };
                let shape: Vec<&str> = mount
                    .split('/')
                    .map(|segment| {
                        if is_placeholder(segment) {
                            "{}"
                        } else {
                            segment
                        }
                    })
                    .collect();
                if fits(mount, route)
                    && !reserved.is_reserved(mount)
                    && taken.insert(shape.join("/"))
                {
                    mounted.push(Mounted {
                        plugin: manifest.id.clone(),
                        route: route.clone(),
                        mount: mount.clone(),
                    });
                }
            }
        }
        // A fixed segment before a placeholder: `/events/past` is not the event `past`.
        mounted.sort_by_key(|page| placeholders(&page.mount).len());
        Self { mounted }
    }

    pub fn mounted(&self) -> &[Mounted] {
        &self.mounted
    }

    /// The page at `path` (canonical) and the path of its route.
    pub fn at(&self, path: &str) -> Option<(&Mounted, String)> {
        self.mounted
            .iter()
            .find_map(|page| Some((page, page.asked(path)?)))
    }

    /// Where the page of `plugin` at `path` (below its own address) answers on the site.
    pub fn address(&self, plugin: &Identifier, path: &str) -> Option<String> {
        self.mounted
            .iter()
            .filter(|page| &page.plugin == plugin)
            .find_map(|page| page.address(path))
    }

    /// `href` of a document of `plugin` as an address of this site.
    pub fn href(&self, plugin: &Identifier, href: &str) -> String {
        let own = own(plugin, href);
        let Some(below) = own.strip_prefix(&mount_for(plugin)) else {
            return own;
        };
        let end = below.find(['?', '#']).unwrap_or(below.len());
        match self.address(plugin, &below[..end]) {
            Some(address) => format!("{address}{}", &below[end..]),
            None => own,
        }
    }

    /// What is claimed, by owner. An address below another of the same plugin is claimed with it.
    fn claims(&self) -> Vec<(String, Claim)> {
        let mut found: BTreeMap<(&Identifier, &str), bool> = BTreeMap::new();
        for page in &self.mounted {
            let path = fixed(&page.mount);
            *found.entry((&page.plugin, path)).or_default() |= path != page.mount;
        }
        let mut claims: Vec<(&Identifier, Claim)> = Vec::new();
        for ((plugin, path), parameter) in found {
            let covered = claims
                .iter()
                .any(|(owner, claim)| *owner == plugin && claim.covers(path));
            if !covered {
                let claim = Claim {
                    path: path.to_owned(),
                    parameter,
                    feed: false,
                    below: false,
                };
                claims.push((plugin, claim));
            }
        }
        claims
            .into_iter()
            .enumerate()
            .map(|(n, (plugin, claim))| (format!("{OWNERS}{plugin}:{n}"), claim))
            .collect()
    }
}

/// The routes of `manifest` that may have an address on the site: its public pages.
pub fn pages(manifest: &Manifest) -> impl Iterator<Item = &Route> {
    manifest
        .routes
        .iter()
        .filter(|route| !route.audience.is_admin() && !route.webhook && route.method == Method::Get)
}

/// Whether `mount` is an address with the placeholders of `route`.
fn fits(mount: &str, route: &Route) -> bool {
    is_address(mount) && placeholders(mount) == placeholders(&route.path)
}

/// What the running plugins show to everyone.
#[derive(Debug, Default)]
pub struct InUse {
    pub addresses: Addresses,
    /// The pieces of each plugin that may show some. (One of an interface before 0.3 declares
    /// none, only the hook.)
    pub pieces: BTreeMap<Identifier, Vec<Piece>>,
    /// Their pages in a signed-in person's own area, by package.
    pub account_pages: Vec<super::account::Declared>,
    /// What the site's script counts for them.
    pub measures: Vec<crate::plugin_events::DeclaredMeasure>,
    /// Those told what visitors do with their pieces.
    pub counted: BTreeSet<Identifier>,
}

/// [`InUse`], read once per change of the site.
#[derive(Debug, Default)]
pub struct InUseCache(Mutex<Option<(i64, Arc<InUse>)>>);

/// The stored choices (none when the document is missing or not one, which is logged).
pub async fn chosen(ctx: &AppContext) -> Result<Chosen> {
    parse(ctx.config.get(DOCUMENT).await?)
}

fn parse(stored: Option<serde_json::Value>) -> Result<Chosen> {
    Ok(stored
        .map(serde_json::from_value)
        .transpose()
        .unwrap_or_else(|error| {
            tracing::error!(%error, document = DOCUMENT, "malformed; no address is chosen");
            None
        })
        .unwrap_or_default())
}

/// The running plugins, by id.
async fn running(ctx: &AppContext) -> Result<Vec<InstalledPlugin>> {
    let mut found = ctx.plugins.list().await?;
    found.retain(|plugin| plugin.active);
    found.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(found)
}

async fn read(ctx: &AppContext) -> Result<InUse> {
    let running = running(ctx).await?;
    let addresses = Addresses::of(
        running.iter().map(|plugin| &plugin.manifest),
        &chosen(ctx).await?,
        ctx.paths.reserved(),
    );
    let account_pages = running.iter().flat_map(super::account::declared).collect();
    let measures = running
        .iter()
        .flat_map(|plugin| crate::plugin_events::declared(&plugin.manifest, &plugin.granted))
        .collect();
    let counted = running
        .iter()
        .filter(|one| crate::plugin_events::hears_of_pieces(&one.manifest, &one.granted))
        .map(|plugin| plugin.id.clone())
        .collect();
    let pieces = running
        .into_iter()
        .filter(|plugin| {
            let hook = crate::themes::placements::piece_hook(&plugin.id);
            plugin.manifest.hooks.iter().any(|known| known.name == hook)
                && (plugin.manifest.pieces.is_empty()
                    || plugin.granted.contains(&Capability::PagePieces))
        })
        .map(|plugin| (plugin.id, plugin.manifest.pieces))
        .collect();
    Ok(InUse {
        addresses,
        pieces,
        account_pages,
        measures,
        counted,
    })
}

/// What is in use now.
pub async fn current(ctx: &AppContext) -> Result<Arc<InUse>> {
    if !ctx.plugins.any_installed() {
        return Ok(Arc::default());
    }
    let epoch = crate::plugins::decision_epoch(&ctx.db).await?;
    let cache = &ctx.plugin_public.in_use.0;
    if let Some((at, known)) = &*cache.lock().unwrap_or_else(PoisonError::into_inner)
        && *at == epoch
    {
        return Ok(Arc::clone(known));
    }
    let read = Arc::new(read(ctx).await?);
    *cache.lock().unwrap_or_else(PoisonError::into_inner) = Some((epoch, Arc::clone(&read)));
    Ok(read)
}

/// Make the claims those of the addresses in use: at startup and after a plugin was enabled,
/// disabled, changed or removed. Nothing is written when they are already.
pub(crate) async fn sync(ctx: &AppContext) -> Result<()> {
    let wanted = read(ctx).await?.addresses.claims();
    let stored = ctx.paths.store().claims_of(OWNERS).await?;
    if stored == wanted {
        return Ok(());
    }
    let lock = ctx.governance.lock().await?;
    let mut tx = lock.db().begin_write().await?;
    let left_out = replace_claims(&mut tx, OWNERS, &wanted, false).await?;
    tx.commit().await?;
    if !left_out.is_empty() {
        tracing::warn!(
            claims = %left_out.join(", "),
            "plugins' pages and the site share an address; the site's page answers"
        );
    }
    lock.release().await
}

/// [`sync`] after a change that stands whatever becomes of the claims.
pub(crate) async fn follow(ctx: &AppContext) {
    if let Err(error) = sync(ctx).await {
        tracing::error!(%error, "the addresses of plugins' pages could not be claimed");
    }
}

/// Choose the addresses of `plugin`'s public pages, by route path, as `actor` holding
/// `paths.administer`. Errors are keyed `addresses.<route path>`. Audited as a change of the
/// site's addresses.
pub async fn save(
    ctx: &AppContext,
    actor: &Actor,
    plugin: &Identifier,
    addresses: &BTreeMap<String, String>,
) -> Result<()> {
    let manifests: Vec<Manifest> = running(ctx)
        .await?
        .into_iter()
        .map(|plugin| plugin.manifest)
        .collect();
    let manifest = manifests
        .iter()
        .find(|manifest| &manifest.id == plugin)
        .ok_or_else(|| Error::not_found("plugin"))?;
    let mut errors = ValidationErrors::new();
    let mut kept = BTreeMap::new();
    for route in pages(manifest) {
        let Some(mount) = addresses.get(&route.path) else {
            continue;
        };
        let mount = mount.trim().trim_end_matches('/');
        let field = format!("addresses.{}", route.path);
        if mount.is_empty() {
            kept.insert(route.path.clone(), String::new());
        } else if !is_address(mount) {
            errors.add(field, msg!("kernel-plugin-address-shape"));
        } else if !fits(mount, route) {
            errors.add(
                field,
                msg!(
                    "kernel-plugin-address-placeholders",
                    names = placeholders(&route.path).join(", ")
                ),
            );
        } else if let Some(segment) = ctx.paths.reserved().reserved_by(mount) {
            errors.add(
                field,
                msg!("kernel-plugin-address-reserved", segment = segment),
            );
        } else if let Some(prefix) = crate::paths::language_prefix(ctx, mount).await? {
            errors.add(field, msg!("paths-alias-language", prefix = prefix));
        } else {
            kept.insert(route.path.clone(), mount.to_owned());
        }
    }
    errors.into_result()?;

    let lock = ctx.governance.lock().await?;
    lock.require(actor, PATHS_ADMINISTER).await?;
    let config = ctx.config.on(lock.db());
    let before = parse(config.get(DOCUMENT).await?)?;
    let mut after = before.clone();
    after.plugins.insert(plugin.clone(), kept.clone());
    let wanted = Addresses::of(&manifests, &after, ctx.paths.reserved());
    // Left out: another plugin's page has it.
    for (route, mount) in kept.iter().filter(|(_, mount)| !mount.is_empty()) {
        let used = wanted
            .mounted
            .iter()
            .any(|page| &page.plugin == plugin && &page.route.path == route);
        if !used {
            return Err(Error::invalid(
                format!("addresses.{route}"),
                msg!("kernel-plugin-address-used", address = mount.as_str()),
            ));
        }
    }
    let mut tx = lock.db().begin_write().await?;
    let owned = format!("{OWNERS}{plugin}:");
    replace_claims(&mut tx, &owned, &[], false).await?;
    for (owner, claim) in wanted.claims() {
        if !owner.starts_with(&owned) {
            continue;
        }
        // Where a manifest's own proposal collides, the plugin was already told: only what is
        // chosen now is refused.
        let route = kept.iter().find(|(_, mount)| fixed(mount) == claim.path);
        match (claim_paths(&mut tx, &owner, Some(&claim)).await, route) {
            (Ok(()), _) => {}
            (Err(Error::Validation(problems)), Some((route, _))) => {
                let mut errors = ValidationErrors::new();
                for message in problems.iter().flat_map(|(_, messages)| messages) {
                    errors.add(format!("addresses.{route}"), message.clone());
                }
                return Err(Error::Validation(errors));
            }
            (Err(Error::Validation(_)), None) => {}
            (Err(error), _) => return Err(error),
        }
    }
    tx.commit().await?;
    config
        .set(
            DOCUMENT,
            &serde_json::to_value(&after).map_err(Error::internal)?,
        )
        .await?;
    drop(config);
    lock.record(
        actor,
        actions::PATHS_SETTINGS_UPDATE,
        Target::config(DOCUMENT),
        json!({ "before": before, "after": after }),
    )
    .await?;
    lock.release().await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(id: &str, routes: &[(&str, &str)]) -> Manifest {
        let mut text =
            format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi_version = \"0.3\"\n");
        for (path, mount) in routes {
            text.push_str(&format!(
                "[[routes]]\nmethod = \"GET\"\npath = \"{path}\"\naudience = \"public\"\n\
                 mount = \"{mount}\"\n"
            ));
        }
        Manifest::parse(text.as_bytes()).expect("a manifest")
    }

    fn events() -> Manifest {
        manifest(
            "events",
            &[
                ("", "/events"),
                ("event/{slug}", "/events/{slug}"),
                ("past", "/events/past"),
            ],
        )
    }

    fn reserved() -> Reserved {
        Reserved::from_routes(["/login", "/admin/x"])
    }

    fn id(text: &str) -> Identifier {
        Identifier::new(text).expect("id")
    }

    #[test]
    fn pages_are_found_at_their_addresses_and_link_there() {
        let addresses = Addresses::of([&events()], &Chosen::default(), &reserved());
        let at = |path: &str| addresses.at(path).map(|(_, route)| route);
        assert_eq!(at("/events").as_deref(), Some(""));
        assert_eq!(at("/events/fair").as_deref(), Some("event/fair"));
        assert_eq!(at("/events/past").as_deref(), Some("past"));
        assert_eq!(at("/events/fair/x"), None);
        assert_eq!(at("/events/<b>"), None);
        assert_eq!(at("/other"), None);

        let events = id("events");
        for (href, address) in [
            ("event/fair?tab=2#map", "/events/fair?tab=2#map"),
            ("/plugins/events/past", "/events/past"),
            ("?page=2", "/events?page=2"),
            ("unknown", "/plugins/events/unknown"),
            ("/about", "/about"),
        ] {
            assert_eq!(addresses.href(&events, href), address, "{href}");
        }
        assert_eq!(own(&events, "past"), "/plugins/events/past");
    }

    #[test]
    fn choices_replace_proposals_and_nothing_takes_what_is_in_use() {
        let mut chosen = Chosen::default();
        let choice = |mount: &str| BTreeMap::from([(String::new(), mount.to_owned())]);
        let plain = || manifest("events", &[("", "/events")]);
        let used = |chosen: &Chosen, manifests: &[Manifest]| -> Vec<String> {
            Addresses::of(manifests, chosen, &reserved())
                .mounted
                .iter()
                .map(|page| format!("{} {}", page.plugin, page.mount))
                .collect()
        };
        chosen.plugins.insert(id("events"), choice("/calendar"));
        assert_eq!(used(&chosen, &[plain()]), ["events /calendar"]);
        for unusable in ["", "/login", "/{x}", "/calendar/{x}", "//x", "/a b"] {
            chosen.plugins.insert(id("events"), choice(unusable));
            assert!(used(&chosen, &[plain()]).is_empty(), "{unusable}");
        }
        let second = manifest("fairs", &[("", "/events")]);
        assert_eq!(
            used(&Chosen::default(), &[plain(), second]),
            ["events /events"]
        );
    }

    #[test]
    fn a_plugins_pages_below_one_address_are_one_claim() {
        let claims = Addresses::of([&events()], &Chosen::default(), &reserved()).claims();
        let claim = |path: &str, parameter| Claim {
            path: path.to_owned(),
            parameter,
            feed: false,
            below: false,
        };
        assert_eq!(
            claims,
            [("plugin:events:0".to_owned(), claim("/events", true))]
        );
        let apart = manifest("a", &[("", "/a"), ("b", "/b"), ("c", "/a/c")]);
        let claims = Addresses::of([&apart], &Chosen::default(), &reserved()).claims();
        assert_eq!(
            claims,
            [
                ("plugin:a:0".to_owned(), claim("/a", false)),
                ("plugin:a:1".to_owned(), claim("/a/c", false)),
                ("plugin:a:2".to_owned(), claim("/b", false)),
            ]
        );
    }
}
