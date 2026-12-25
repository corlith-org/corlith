//! Closing the site, or parts of it (`site:gate`).
//!
//! **What can never be closed.** [`stays_open`] is asked before anything else, needs neither the
//! database nor a rule, and names the administration, everything of signing in, one's own
//! account, and the files those pages are made of. The health check and the site's assets are
//! answered outside this layer altogether; so is a package that signs people in
//! (`accounts:sign_in`), since an administrator may come in that way. Whoever may open the
//! administration passes every rule: no rule can lock an administrator out, nor hide from them
//! what it hides from others.
//!
//! **What is closed is closed everywhere.** [`guard`] answers for the page, under each of its
//! addresses ([`addresses_of`]); [`watch`] keeps the closed items out of every list, search, feed,
//! the sitemap, menus, the web API and what packages are told visitors may see, for whoever does
//! not pass (`entity.restrict_query`, which also decides on a single item, and with it on the
//! private files of one); those of an account's card ask [`admits_card`]. Where the whole site
//! is closed, pages that stay open are drawn without menus and zones ([`super::is_bare`]) and
//! the web API answers nobody ([`admits_api`]), also where the rule leaves something open.
//! What a rule leaves open is decided for an item as a whole ([`excepted`], and [`left_open`] for
//! lists): one address outside, and it is closed at all of them. A public file of the media library stays
//! public: whoever has its address may fetch it.
//!
//! **Who passes** has one of the rule's roles, or a sealed cookie ([`COOKIE`], [`BROWSER_COOKIE`])
//! gained with the rule's password or a private link of an administrator's, and none of the roles
//! the rule keeps out. A new password ends every pass gained
//! with the old one; [`end_links`] ends those of links, and signing out all of them ([`leave`]). The
//! password is asked for on a page of the host's below `/login`, compared without telling how much
//! of it was right, limited per client, network and rule ([`Tries`]), and never logged; the package
//! never sees what a visitor typed.
//!
//! **Not found** ([`GateAnswer::NotFound`]) is the answer the site gives where nothing is
//! ([`unknown`]), and no redirect names what is closed so ([`names_hidden`]). It holds against every
//! other rule: they answer as if nothing were there ([`shut`]).
//!
//! **Failing closed.** Rules hold while their package is installed and an administrator has not
//! switched it off: also when it crashed, or an update waits. No version that does not ask for the
//! right replaces one that does unless an administrator approves it (`corlith_plugin::PluginManager`:
//! an update waits for review, a failed probation holds the package). Rules that cannot be read answer
//! with an error, never with the page. While any rule exists no page is kept for other visitors
//! ([`Visit`], [`crate::pages::PageCache::bypass_reason`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::extract::{FromRequestParts, Path, Query as UrlQuery, Request, State};
use axum::http::header::{CACHE_CONTROL, LOCATION, RETRY_AFTER};
use axum::http::request::Parts;
use axum::http::{HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, TimeDelta, Utc};
use corlith_api::limits::Buckets;
use corlith_auth::Principal;
use corlith_core::hooks::{HookBus, handler_fn};
use corlith_core::{Error, Identifier, Result, msg};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::{EntityHook, Restriction};
use corlith_http::{HttpError, Inertia, Props};
use corlith_media::ClientKey;
use corlith_paths::canonical;
use corlith_plugin::services::ServiceError;
use corlith_plugin::ui::{UiDocument, UiNode};
use corlith_plugin::visitors::{
    GateAnswer, GateException, GateRule, GateScope, GateStatus, GateStay,
};
use corlith_plugin::{Capability, ServiceResult};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Keys, Visit, after, here, site};
use crate::boxed::Boxed;
use crate::context::AppContext;
use crate::extract::Input;
use crate::language::{Language, LanguageSettings, RequestLanguage};
use crate::paths::resolve::AliasFound;

pub const COOKIE: &str = "corlith-pass";
/// Holds the passes that end when the browser closes.
pub const BROWSER_COOKIE: &str = "corlith-pass-browser";
/// How long a pass gained with a password works if the rule does not say, and at most one gained
/// with a link.
pub const DAYS: i64 = 30;
/// Browsers may bring their cookies back when they start again: such a pass ends after a day.
pub const BROWSER_DAYS: i64 = 1;
/// Longest a private link works.
pub const MAX_LINK_DAYS: i64 = 365;
pub const TRIES_PER_MINUTE: u32 = 10;
/// Of all clients of one network together (a /24, or a /48 of IPv6).
pub const TRIES_PER_NETWORK: u32 = 60;
/// For one rule, from wherever they come: far more than visitors need, far fewer than guessing does.
pub const TRIES_PER_RULE: u32 = 600;
/// Most rules one browser keeps a pass for.
const MAX_PASSES: usize = 20;
/// Most items one rule for a path can name one by one; past it all of the type are closed.
const MAX_ITEMS: u64 = 2_000;
/// Most items all rules of one query name, below what a query may be narrowed by
/// ([`corlith_entity::MAX_RESTRICTION_SIZE`]); past it, too, all of the type are closed.
const MAX_NAMED: usize = 8_000;

const KIND: &str = "gate";
/// What links of each rule must name to work ([`LinkKeys`]): secrets, which a copy without personal
/// data does not have.
pub const LINKS_KIND: &str = "gate_link_keys";
const PASS_PURPOSE: &str = "corlith-gate-pass-v1";
const BROWSER_PURPOSE: &str = "corlith-gate-pass-browser-v1";
const LINK_PURPOSE: &str = "corlith-gate-link-v1";
pub(crate) const PASS_ROUTE: &str = "/login/pass/{plugin}/{rule}";
/// The token is in the query, which the access log leaves out.
pub(crate) const LINK_ROUTE: &str = "/login/link";
const ADMIN_ACCESS: &str = "admin.access";

/// First segments no rule closes (see the module documentation).
const OPEN: [&str; 15] = [
    "admin",
    "login",
    // The link the operator makes for somebody who cannot sign in (`corlith user sign-in-link`).
    "sign-in-link",
    "logout",
    "register",
    "verify",
    "forgot-password",
    "reset-password",
    "account",
    "plugin-assets",
    "files",
    ".well-known",
    "robots.txt",
    "ads.txt",
    "security.txt",
];

/// Whether `path`, as the routes see it, is answered whatever rules say.
fn stays_open(path: &str) -> bool {
    let first = path.trim_start_matches('/').split('/').next();
    first.is_some_and(|first| OPEN.contains(&first))
}

/// The package whose own address `path` is below.
fn package_at(path: &str) -> Option<Identifier> {
    let id = path.strip_prefix("/plugins/")?.split('/').next()?;
    Identifier::new(id).ok()
}

pub(super) async fn set(
    ctx: &AppContext,
    plugin: &Identifier,
    rules: Vec<GateRule>,
) -> ServiceResult<()> {
    let closes_core = rules
        .iter()
        .filter_map(|rule| rule.scope.path.as_deref())
        .find(|path| canonical::canonicalise(path).is_none_or(|path| stays_open(&path)));
    if let Some(path) = closes_core {
        return Err(ServiceError::invalid(format!(
            "`{path}` belongs to the core and is never closed"
        )));
    }
    let settings = ctx.languages.settings().await?;
    let languages: Vec<&Language> = settings.languages.iter().collect();
    for rule in &rules {
        let page = match &rule.answer {
            GateAnswer::Page { path } => Some(path),
            _ => None,
        };
        let open = rule.except.iter().filter_map(|open| open.path.as_ref());
        for path in rule.scope.path.iter().chain(page).chain(open) {
            if let Some((_, rest)) = below_a_language(&settings, &languages, path) {
                return Err(ServiceError::invalid(format!(
                    "`{path}` begins with a language's address; name the page without it, \
                     `{rest}`, which is meant in every language"
                )));
            }
        }
    }
    // Links end with their rule, and with its leave to have any: one of the same name that is set
    // later has its own.
    let keeps = |name: &String| {
        rules
            .iter()
            .any(|rule| rule.private_link && rule.name == *name)
    };
    let keys: LinkKeys = site::get(&ctx.db, plugin, LINKS_KIND).await?;
    if !keys.keys().all(keeps) {
        site::change(ctx, plugin, LINKS_KIND, |keys: &mut LinkKeys| {
            keys.retain(|name, _| keeps(name));
        })
        .await?;
    }
    site::set(ctx, plugin, KIND, &rules).await
}

/// That of `languages` whose address `path` begins with, and what is left without it: the
/// routes, and so the rules, see no more of it.
fn below_a_language<'a>(
    settings: &LanguageSettings,
    languages: &[&'a Language],
    path: &str,
) -> Option<(&'a Language, String)> {
    let path = canonical::canonicalise(path)?;
    languages.iter().find_map(|language| {
        let prefix = settings.prefix_of(language).to_lowercase();
        let top = format!("/{prefix}");
        if prefix.is_empty() || !is_below(&path, &top) {
            return None;
        }
        let rest = &path[top.len()..];
        let rest = if rest.is_empty() { "/" } else { rest };
        Some((*language, rest.to_owned()))
    })
}

/// `rule` where `settings` have a language it was made without, whose address its path begins with:
/// it closes what the routes see there now, in every language (all of the site, for that address
/// itself). A page it sends others to is named no longer, or what is closed might open.
fn with_languages(mut rule: GateRule, settings: &LanguageSettings) -> GateRule {
    if !settings.resolution.url_prefix {
        return rule;
    }
    let enabled: Vec<&Language> = settings.enabled().collect();
    let rest = |path: &String| below_a_language(settings, &enabled, path).map(|(_, rest)| rest);
    if let Some(rest) = rule.scope.path.as_ref().and_then(rest) {
        rule.scope.path = Some(rest);
    }
    if let GateAnswer::Page { path } = &mut rule.answer
        && rest(path).is_some()
    {
        path.clear();
    }
    // The same for what it leaves open.
    rule.except
        .retain(|open| open.path.as_ref().and_then(rest).is_none());
    rule
}

type Rules = Vec<(Identifier, GateRule)>;

/// The rules that hold, whatever the time.
async fn load(ctx: &AppContext) -> Result<Rules> {
    if !ctx.plugins.any_installed() {
        return Ok(Rules::new());
    }
    let off = ctx.plugins.switched_off();
    let set: Vec<(Identifier, Vec<GateRule>)> = site::all(&ctx.db, KIND).await?;
    if set.is_empty() {
        return Ok(Rules::new());
    }
    let settings = ctx.languages.settings().await?;
    Ok(set
        .into_iter()
        .filter(|(plugin, _)| !off.contains(plugin) && !gave_up(ctx, plugin))
        .flat_map(|(plugin, rules)| rules.into_iter().map(move |rule| (plugin.clone(), rule)))
        .map(|(plugin, rule)| (plugin, with_languages(rule, &settings)))
        .collect())
}

/// Whether `plugin` runs without asking for the right: its rules are over. Only an administrator
/// brings such a version in after one that asks (see the module documentation).
fn gave_up(ctx: &AppContext, plugin: &Identifier) -> bool {
    let manifest = ctx.plugins.manager().running_manifest(plugin);
    manifest.is_some_and(|manifest| !manifest.capabilities.contains(&Capability::SiteGate))
}

/// [`load`], once per request.
async fn rules_of(ctx: &AppContext, visit: &Visit) -> Result<Arc<Rules>> {
    let rules = visit
        .gate
        .get_or_try_init(|| async { load(ctx).await.map(Arc::new) });
    rules.await.cloned()
}

/// Whether the time of `scope` is now. What is made of the answer holds until the next time it
/// changes.
fn is_now(scope: &GateScope, now: DateTime<Utc>) -> bool {
    let time = |text: &Option<String>| {
        let text = text.as_deref()?;
        let time = DateTime::parse_from_rfc3339(text).ok()?;
        Some(time.with_timezone(&Utc))
    };
    let (from, until) = (time(&scope.from), time(&scope.until));
    for change in [from, until].into_iter().flatten() {
        if change > now {
            corlith_cache::lifetime::valid_until(change);
        }
    }
    from.is_none_or(|from| from <= now) && until.is_none_or(|until| now < until)
}

fn is_whole(scope: &GateScope) -> bool {
    scope.subtype.is_none()
        && scope.item.is_none()
        && scope.path.as_deref().is_none_or(|path| path == "/")
}

/// Whether `path` is `top` or below it (both canonical).
fn is_below(path: &str, top: &str) -> bool {
    top == "/"
        || path
            .strip_prefix(top)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

// ---------------------------------------------------------------------------------------
// Passes

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Pass {
    until: i64,
    how: How,
    /// When it was gained: a rule may let people stay for less by now. Those of before this was
    /// kept worked for [`DAYS`].
    #[serde(default)]
    since: Option<i64>,
}

impl Pass {
    /// Whether one gained with a password, found in the cookie that ends with the browser or not,
    /// still lets in at `now`, as `rule` is by now.
    fn is_fresh(&self, rule: &GateRule, with_browser: bool, now: i64) -> bool {
        let days = match rule.stay {
            None => DAYS,
            Some(GateStay::Days(days)) => i64::from(days),
            Some(GateStay::Browser) if with_browser => BROWSER_DAYS,
            Some(GateStay::Browser) => return false,
        };
        let since = self.since.unwrap_or(self.until - DAYS * DAY);
        now < self.until && now < since + days * DAY
    }
}

/// In seconds.
const DAY: i64 = 86_400;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum How {
    /// The digest of the password it was gained with.
    Password(String),
    /// What links of the rule named when it was made.
    Link(String),
}

type Passes = BTreeMap<String, Pass>;

fn name_of(plugin: &Identifier, rule: &GateRule) -> String {
    format!("{plugin}/{}", rule.name)
}

/// The digest of the password in force for `rule`; `None`: none is set.
async fn password(
    ctx: &AppContext,
    keys: &Keys,
    plugin: &Identifier,
    rule: &GateRule,
) -> Result<Option<String>> {
    let Some(setting) = &rule.password_setting else {
        return Ok(None);
    };
    let name = format!("{}.{setting}", crate::host::config_prefix(plugin));
    let Some(stored) = ctx.config.get(&name).await? else {
        return Ok(None);
    };
    let value = crate::plugin_secrets::open(&ctx.kv, &name, &stored).await?;
    Ok(value
        .as_ref()
        .and_then(Value::as_str)
        .filter(|password| !password.is_empty())
        .map(|password| digest(keys, plugin, rule, password)))
}

fn digest(keys: &Keys, plugin: &Identifier, rule: &GateRule, password: &str) -> String {
    keys.digest("gate-password", &[plugin.as_str(), &rule.name, password])
}

/// By rule, a random value its links and the passes gained with them name. Another one ends them
/// all; so does uninstalling the package, which forgets it.
type LinkKeys = BTreeMap<String, String>;

fn fresh_key() -> String {
    let mut key = [0_u8; 16];
    rand::fill(&mut key);
    hex::encode(key)
}

/// What links of `rule` must name; `None`: none was made yet.
async fn link_key(ctx: &AppContext, plugin: &Identifier, rule: &str) -> Result<Option<String>> {
    let mut keys: LinkKeys = site::get(&ctx.db, plugin, LINKS_KIND).await?;
    Ok(keys.remove(rule))
}

/// The cookies passes are kept in: the name, what it is sealed for, and whether it ends with the
/// browser.
const JARS: [(&str, &str, bool); 2] = [
    (COOKIE, PASS_PURPOSE, false),
    (BROWSER_COOKIE, BROWSER_PURPOSE, true),
];

fn kept(ctx: &AppContext, keys: &Keys, visit: &Visit, cookie: &str, purpose: &str) -> Passes {
    let mut passes: Passes = visit
        .cookie(cookie)
        .and_then(|text| keys.open(purpose, "", &text))
        .unwrap_or_default();
    let now = ctx.clock.now().timestamp();
    passes.retain(|_, pass| pass.until > now);
    passes
}

/// The names of the rules this browser holds a pass for that still counts.
async fn passed(ctx: &AppContext, visit: &Visit, rules: &Rules) -> Result<BTreeSet<String>> {
    let mut good = BTreeSet::new();
    let now = ctx.clock.now().timestamp();
    for (cookie, purpose, with_browser) in JARS {
        if visit.cookie(cookie).is_none() {
            continue;
        }
        let keys = Keys::of(ctx).await?;
        let passes = kept(ctx, &keys, visit, cookie, purpose);
        for (plugin, rule) in rules {
            let name = name_of(plugin, rule);
            let Some(pass) = passes.get(&name) else {
                continue;
            };
            let counts = match &pass.how {
                How::Password(with) => {
                    pass.is_fresh(rule, with_browser, now)
                        && password(ctx, &keys, plugin, rule).await?.as_ref() == Some(with)
                }
                How::Link(key) => {
                    rule.private_link
                        && link_key(ctx, plugin, &rule.name).await?.as_ref() == Some(key)
                }
            };
            if counts {
                good.insert(name);
            }
        }
    }
    Ok(good)
}

async fn give(
    ctx: &AppContext,
    visit: &Visit,
    name: String,
    pass: Pass,
    with_browser: bool,
) -> Result<()> {
    let keys = Keys::of(ctx).await?;
    let (cookie, purpose, _) = JARS[usize::from(with_browser)];
    let mut passes = kept(ctx, &keys, visit, cookie, purpose);
    passes.insert(name.clone(), pass);
    while passes.len() > MAX_PASSES {
        let others = passes.iter().filter(|(known, _)| **known != name);
        let first = others.min_by_key(|(_, pass)| pass.until);
        let Some(first) = first.map(|(known, _)| known.clone()) else {
            break;
        };
        passes.remove(&first);
    }
    let text = keys.seal(purpose, "", &passes)?;
    if with_browser {
        visit.set_passing_cookie(cookie.to_owned(), text);
        return Ok(());
    }
    // As long as the last of them; each ends by itself.
    let last = passes.values().map(|pass| pass.until).max().unwrap_or(0);
    let left = last - ctx.clock.now().timestamp();
    visit.set_cookie(cookie.to_owned(), text, (left + DAY - 1) / DAY);
    Ok(())
}

/// Forget the passes of this browser: somebody signs out.
pub fn leave() {
    let visit = here();
    for (cookie, ..) in JARS {
        if visit.cookie(cookie).is_some() {
            visit.forget_cookie(cookie.to_owned());
        }
    }
}

/// The tries of passwords this process admits, each minute.
#[derive(Debug)]
pub(super) struct Tries {
    clients: Buckets<ClientKey>,
    networks: Buckets<ClientKey>,
    rules: Buckets<String>,
}

impl Default for Tries {
    fn default() -> Self {
        Self {
            clients: Buckets::per_minute(TRIES_PER_MINUTE),
            networks: Buckets::per_minute(TRIES_PER_NETWORK),
            rules: Buckets::per_minute(TRIES_PER_RULE),
        }
    }
}

impl Tries {
    /// Whether `client` may try the password of `rule` now, or how long to wait. What is refused
    /// a client takes nothing from its network, nor what is refused a network from the rule.
    fn admit(
        &self,
        client: ClientKey,
        rule: &str,
        now: Duration,
    ) -> std::result::Result<(), Duration> {
        self.clients.admit(&client, now)?;
        if let Some(network) = client.network() {
            self.networks.admit(&network, now)?;
        }
        self.rules.admit(&rule.to_owned(), now)
    }
}

// ---------------------------------------------------------------------------------------
// Pages

/// Notes on `visit`, that of an answer made outside [`guard`], what is closed to its visitor.
pub(super) async fn mark(ctx: &AppContext, visit: &Visit, parts: &Parts) {
    let bare = async {
        let rules = rules_of(ctx, visit).await?;
        if rules.is_empty() {
            return Ok(false);
        }
        visit.gated.store(true, Ordering::Relaxed);
        let principal = crate::principal::resolve(ctx, parts).await?;
        let roles = principal.roles.iter().map(AsRef::as_ref).collect();
        let closed = unpassed(ctx, visit, &rules, is_staff(&principal), &roles).await?;
        Ok::<bool, Error>(closed.iter().any(|(_, rule)| is_whole(&rule.scope)))
    };
    let bare = bare.await.unwrap_or_else(|error| {
        tracing::error!(%error, "whether the site is closed to a visitor is not known");
        visit.gated.store(true, Ordering::Relaxed);
        true
    });
    if bare {
        visit.bare.store(true, Ordering::Relaxed);
    }
}

/// The rules `visitor` does not pass, of those that hold now.
async fn unpassed(
    ctx: &AppContext,
    visit: &Visit,
    rules: &Rules,
    staff: bool,
    roles: &BTreeSet<&str>,
) -> Result<Rules> {
    if staff || rules.is_empty() {
        return Ok(Rules::new());
    }
    let now = ctx.clock.now();
    let passed = passed(ctx, visit, rules).await?;
    Ok(rules
        .iter()
        .filter(|(plugin, rule)| {
            is_now(&rule.scope, now)
                && (is_kept_out(rule, roles)
                    || !rule.roles.iter().any(|role| roles.contains(role.as_str()))
                        && !passed.contains(&name_of(plugin, rule)))
        })
        .cloned()
        .collect())
}

/// Whether one of `roles` is not to pass `rule`, whatever else would let them.
fn is_kept_out(rule: &GateRule, roles: &BTreeSet<&str>) -> bool {
    rule.kept_out
        .iter()
        .any(|role| roles.contains(role.as_str()))
}

fn is_staff(principal: &Principal) -> bool {
    principal.is_admin || principal.can(ADMIN_ACCESS)
}

/// An item as rules see it.
struct Item {
    id: Uuid,
    /// What is shown there: the item itself, or its translation.
    shown: Uuid,
    entity_type: Identifier,
    subtype: String,
    title: String,
    paths: Vec<String>,
}

/// The item whose page `path` is, published or not: its internal address, or an alias `principal`
/// would find in language `code` if nothing were closed. A translation is its original.
async fn item_at(
    ctx: &AppContext,
    principal: &Principal,
    path: &str,
    code: &str,
) -> Result<Option<Item>> {
    let card = path
        .strip_prefix(crate::cards::PAGE_PREFIX)
        .and_then(|rest| rest.strip_prefix('/')?.split('/').next())
        .and_then(|id| Uuid::parse_str(id).ok());
    let routed = || {
        ctx.paths.routed().iter().find_map(|routed| {
            let nil = Uuid::nil();
            let internal = routed.internal_path(nil);
            let base = internal.strip_suffix(&nil.to_string())?;
            let id = path.strip_prefix(base)?.split('/').next()?;
            Uuid::parse_str(id).ok()
        })
    };
    let id = match (card.or_else(routed), canonical::canonicalise(path)) {
        (Some(id), _) => id,
        (None, None) => return Ok(None),
        (None, Some(path)) => {
            // One that names what the visitor may not know of is an unknown address, as the page is.
            let found = crate::paths::resolve::alias_for_visit(ctx, principal, &path, code);
            match ungated(found).await? {
                AliasFound::Item(hit) => hit.entity_id,
                AliasFound::Hidden | AliasFound::Nothing => return Ok(None),
            }
        }
    };
    let stored = |id| async move {
        match ctx.entities.get_raw(id).await {
            Ok(entity) => Ok(Some(entity)),
            Err(Error::NotFound(_)) => Ok(None),
            Err(error) => Err(error),
        }
    };
    let Some(shown) = stored(id).await? else {
        return Ok(None);
    };
    let original = match shown.translation_of {
        Some(original) => stored(original).await?,
        None => Some(shown.clone()),
    };
    let Some(original) = original else {
        return Ok(None);
    };
    let paths: Vec<(String,)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .column("path")
                .from(corlith_paths::schema::ALIASES)
                .and_where(Expr::col("entity_id").eq(original.id))
                .to_owned(),
        )
        .await?;
    Ok(Some(Item {
        id: original.id,
        shown: shown.id,
        entity_type: original.entity_type,
        subtype: original.subtype.to_string(),
        title: shown.title,
        paths: paths.into_iter().map(|(path,)| path).collect(),
    }))
}

/// How a rule closes a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Closed {
    No,
    /// By the address asked for.
    Address,
    /// By the item found there.
    Item,
}

/// Every address `path` is answered at too: a listing's page and a package's have one inside the
/// site and may have one an administrator chose. A rule that names either closes both.
async fn addresses_of(ctx: &AppContext, path: &str) -> Result<Vec<String>> {
    let mut all = vec![path.to_owned()];
    // A listing shown as the home page is at `/`, and closed there as at its own address.
    if path == crate::paths::HOME
        && let Some(home) = crate::home::listing(ctx).await?
    {
        all.extend(home.page.map(|page| page.path));
        all.push(format!("{}{}", crate::listings::INTERNAL_PREFIX, home.name));
    }
    if let Some(routed) = crate::listings::route(ctx, path).await? {
        all.extend(canonical::canonicalise(&routed.internal()));
    }
    if let Some(below) = path.strip_prefix(crate::listings::INTERNAL_PREFIX) {
        let (name, rest) = below.split_once('/').unwrap_or((below, ""));
        let listings = crate::listings::stored(ctx).await?;
        let page = listings
            .iter()
            .find(|listing| listing.name.as_str() == name)
            .and_then(|listing| listing.page.as_ref());
        if let Some(page) = page {
            all.push(
                format!("{}/{rest}", page.path)
                    .trim_end_matches('/')
                    .to_owned(),
            );
        }
    }
    let in_use = crate::plugin_public::addresses::current(ctx).await?;
    if let Some((mounted, below)) = in_use.addresses.at(path) {
        all.push(
            format!("/plugins/{}/{below}", mounted.plugin)
                .trim_end_matches('/')
                .to_owned(),
        );
    }
    if let Some(plugin) = package_at(path) {
        let below = path
            .strip_prefix(&format!("/plugins/{plugin}"))
            .unwrap_or_default();
        all.extend(
            in_use
                .addresses
                .address(&plugin, below.trim_start_matches('/')),
        );
    }
    Ok(all)
}

/// What is asked for, as rules see it.
struct Asked {
    /// Its addresses ([`addresses_of`]). Empty: an address that has no canonical form, which any
    /// rule for a path may mean.
    paths: Vec<String>,
    item: Option<Item>,
    /// The item is the site's home page: it has its own addresses and `/`.
    home: bool,
}

fn closes(rule: &GateRule, asked: &Asked) -> Closed {
    match closed_by(rule, asked) {
        Closed::No => Closed::No,
        _ if rule.except.iter().any(|open| excepted(rule, open, asked)) => Closed::No,
        closed => closed,
    }
}

/// Whether `open` leaves `asked` open of what `rule` closes. For an item, by what it is and all its
/// addresses, never by the one asked for: [`left_open`] says the same for lists. For anything else
/// by its address; what has none of its own form is not left open.
fn excepted(rule: &GateRule, open: &GateException, asked: &Asked) -> bool {
    let top = |path: &Option<String>| path.as_deref().map(canonical::canonicalise);
    let Some(item) = &asked.item else {
        let Some(Some(path)) = top(&open.path) else {
            return false;
        };
        return open.subtype.is_none()
            && open.item.is_none()
            && asked.paths.iter().any(|asked| match path.as_str() {
                "/" => asked == "/",
                path => is_below(asked, path),
            });
    };
    let is_open_path = match &open.path {
        None => true,
        // The home page's item is what the start page shows.
        Some(_) if asked.home && opens_start(rule, open) => true,
        Some(_) => {
            let tops = open_tops(rule, open);
            let closed = top(&rule.scope.path).flatten();
            let closed = closed.as_deref().unwrap_or("/");
            let closed = item.paths.iter().filter(|path| is_below(path, closed));
            let mut closed = closed.peekable();
            closed.peek().is_some() && closed.all(|path| tops.iter().any(|top| is_below(path, top)))
        }
    };
    is_open_path
        && open
            .subtype
            .as_ref()
            .is_none_or(|subtype| *subtype == item.subtype)
        && open
            .item
            .as_ref()
            .is_none_or(|id| Uuid::parse_str(id).is_ok_and(|id| id == item.id))
}

/// The addresses `rule` leaves open for the items `open` means, that of `open` and of the others
/// that mean the same items: an item has one in each language. The start page is that of the home
/// page's item alone ([`opens_start`]).
fn open_tops(rule: &GateRule, open: &GateException) -> Vec<String> {
    let same = rule.except.iter().filter(|other| means_same(other, open));
    let paths = same.filter_map(|open| canonical::canonicalise(open.path.as_deref()?));
    paths.filter(|path| path != "/").collect()
}

/// Whether `rule` leaves the start page open for the items `open` means.
fn opens_start(rule: &GateRule, open: &GateException) -> bool {
    let mut same = rule.except.iter().filter(|other| means_same(other, open));
    same.any(|open| {
        open.path
            .as_deref()
            .and_then(canonical::canonicalise)
            .as_deref()
            == Some("/")
    })
}

/// Whether two exceptions differ in their addresses alone.
fn means_same(one: &GateException, other: &GateException) -> bool {
    one.subtype == other.subtype && one.item == other.item
}

fn closed_by(rule: &GateRule, asked: &Asked) -> Closed {
    // The page a rule sends others to is open to them.
    if let GateAnswer::Page { path: page } = &rule.answer
        && canonical::canonicalise(page).is_some_and(|page| {
            let own = asked.item.as_ref().filter(|_| asked.home);
            asked.paths.contains(&page)
                || own.is_some_and(|item| page == crate::paths::HOME || item.paths.contains(&page))
        })
    {
        return Closed::No;
    }
    let scope = &rule.scope;
    if is_whole(scope) {
        return Closed::Address;
    }
    let item = asked.item.as_ref();
    let top = scope.path.as_deref().filter(|path| *path != "/");
    let top = top.and_then(canonical::canonicalise);
    let below =
        |top: &String| asked.paths.is_empty() || asked.paths.iter().any(|path| is_below(path, top));
    let item_below =
        |top: &String| item.is_some_and(|item| item.paths.iter().any(|path| is_below(path, top)));
    if scope.subtype.is_none() && scope.item.is_none() {
        return match &top {
            // `set` takes no path without a canonical form.
            None => Closed::Address,
            Some(top) if below(top) => Closed::Address,
            Some(top) if item_below(top) => Closed::Item,
            Some(_) => Closed::No,
        };
    }
    let Some(item) = item else { return Closed::No };
    let is_it = scope
        .subtype
        .as_ref()
        .is_none_or(|subtype| *subtype == item.subtype)
        && scope
            .item
            .as_ref()
            .is_none_or(|id| Uuid::parse_str(id).is_ok_and(|id| id == item.id))
        && top.as_ref().is_none_or(|top| below(top) || item_below(top));
    if is_it { Closed::Item } else { Closed::No }
}

/// Whether a rule of `plugin` leaves `asked` alone because of whose address it is: its own
/// package's pages, which it knows of itself, and packages that sign people in.
fn is_spared(ctx: &AppContext, plugin: &Identifier, asked: &Asked) -> bool {
    asked.paths.iter().any(|path| {
        package_at(path)
            .is_some_and(|at| at == *plugin || super::holds(ctx, &at, &Capability::AccountsSignIn))
    })
}

/// What a visitor who passes none of some rules is told of what they close.
struct Shut<'a> {
    /// The rule whose answer it is; `None`: that nothing is there.
    by: Option<(&'a Identifier, &'a GateRule)>,
    /// One of the rules hides it: nothing in the answer may tell that something is there.
    hidden: bool,
}

/// How `rules` close `asked` to `who`, who passes none of them: the first of them answers. Where
/// one says that nothing is there, they answer as at an address below which nothing is: what
/// closes the item is out of it, what closes the address still counts, in its order. (Always
/// "not found" would tell of the item where the whole site has another answer.)
fn shut<'a>(
    ctx: &AppContext,
    rules: &'a Rules,
    who: &Principal,
    asked: &Asked,
) -> Option<Shut<'a>> {
    if asked.paths.iter().any(|path| stays_open(path)) {
        return None;
    }
    let roles = who.roles.iter().map(AsRef::as_ref).collect();
    let mut closing = rules
        .iter()
        .filter(|(plugin, rule)| match closes(rule, asked) {
            Closed::No => false,
            Closed::Address => !is_spared(ctx, plugin, asked),
            Closed::Item => {
                let item = asked.item.as_ref();
                let sees = item.is_some_and(|item| sees_all_of(who, item));
                (!sees || is_kept_out(rule, &roles)) && !is_spared(ctx, plugin, asked)
            }
        })
        .map(|(plugin, rule)| (plugin, rule))
        .peekable();
    let first = *closing.peek()?;
    if !closing.any(|(_, rule)| rule.answer == GateAnswer::NotFound) {
        return Some(Shut {
            by: Some(first),
            hidden: false,
        });
    }
    // A listing has a second address, which one that is not there would not have. All that is
    // below the address of a package has both.
    let is_package = asked.paths.iter().any(|path| package_at(path).is_some());
    let known = if is_package { asked.paths.len() } else { 1 };
    let nothing = Asked {
        paths: asked.paths.iter().take(known).cloned().collect(),
        item: None,
        home: false,
    };
    let by = rules.iter().find(|(plugin, rule)| {
        closes(rule, &nothing) != Closed::No && !is_spared(ctx, plugin, asked)
    });
    // The start page is there whatever is hidden: without its item it shows the list.
    if by.is_none() && asked.home && asked.paths.iter().any(|path| path == crate::paths::HOME) {
        return None;
    }
    Some(Shut {
        by: by
            .filter(|(_, rule)| rule.answer != GateAnswer::NotFound)
            .map(|(plugin, rule)| (plugin, rule)),
        hidden: true,
    })
}

tokio::task_local! {
    /// While the answer would be given if nothing were closed.
    static UNGATED: ();
}

/// `work` as if nothing were closed. Decided apart: what is remembered of this request is what
/// holds with the rules.
async fn ungated<F: Future>(work: F) -> F::Output {
    UNGATED
        .scope((), crate::EntityAccess::deciding_apart(work))
        .await
}

/// Stands before every page: see the module documentation.
pub(crate) async fn guard(State(ctx): State<AppContext>, request: Request, next: Next) -> Response {
    if !ctx.plugins.any_installed() {
        return next.run(request).await;
    }
    let open = stays_open(request.uri().path());
    let (mut parts, body) = request.into_parts();
    let visit = here();
    let rules = match rules_of(&ctx, &visit).await {
        Ok(rules) => rules,
        // What is always open is so also now, but nothing else is shown beside it, nor kept.
        Err(error) if open => {
            tracing::error!(%error, "the rules that close parts of the site cannot be read");
            visit.gated.store(true, Ordering::Relaxed);
            visit.bare.store(true, Ordering::Relaxed);
            return next.run(Request::from_parts(parts, body)).await;
        }
        Err(error) => return HttpError::from(error).into_response(),
    };
    if rules.is_empty() {
        return next.run(Request::from_parts(parts, body)).await;
    }
    visit.gated.store(true, Ordering::Relaxed);
    let mut response = match decide(&ctx, &visit, &rules, open, &mut parts).await {
        Ok(None) => {
            let looks = !open && matches!(parts.method, Method::GET | Method::HEAD);
            let hides = |(_, rule): &(Identifier, GateRule)| rule.answer == GateAnswer::NotFound;
            let asked = (looks && rules.iter().any(hides)).then(|| parts.clone());
            let response = next.run(Request::from_parts(parts, body)).await;
            match asked {
                Some(asked) => without_names(&ctx, &visit, &rules, &asked, response).await,
                None => response,
            }
        }
        Ok(Some(answer)) => answer,
        Err(error) if open => {
            tracing::error!(error = ?error, "whether the site is closed to a visitor is not known");
            visit.bare.store(true, Ordering::Relaxed);
            next.run(Request::from_parts(parts, body)).await
        }
        Err(error) => error.into_response(),
    };
    let kept_from_all = response
        .headers()
        .get(CACHE_CONTROL)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("no-store"));
    // What is always open keeps its own policy (the files of a page, a private file).
    if !open && !kept_from_all {
        response
            .headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    }
    response
}

/// `response`, or the answer of an unknown address where it leads to a page of this site that is
/// closed as if it were not there: an old address would name it.
async fn without_names(
    ctx: &AppContext,
    visit: &Visit,
    rules: &Rules,
    asked: &Parts,
    response: Response,
) -> Response {
    use corlith_http::headers::{X_INERTIA_LOCATION, X_INERTIA_REDIRECT};
    // The app is told where to go in headers of its own.
    let to = [LOCATION, X_INERTIA_LOCATION, X_INERTIA_REDIRECT]
        .iter()
        .find_map(|name| response.headers().get(name)?.to_str().ok())
        .map(str::to_owned);
    let Some(to) = to else { return response };
    match names_hidden(ctx, visit, rules, asked, &to).await {
        Ok(false) => response,
        Ok(true) => crate::paths::resolve::closed(),
        Err(error) => HttpError::from(error).into_response(),
    }
}

async fn names_hidden(
    ctx: &AppContext,
    visit: &Visit,
    rules: &Rules,
    parts: &Parts,
    to: &str,
) -> Result<bool> {
    let Some(to) = super::links::local(ctx, to) else {
        return Ok(false);
    };
    let path = to.split(['?', '#']).next().unwrap_or_default();
    let principal = crate::principal::resolve(ctx, parts).await?;
    let roles = principal.roles.iter().map(AsRef::as_ref).collect();
    let rules = unpassed(ctx, visit, rules, is_staff(&principal), &roles).await?;
    let settings = ctx.languages.settings().await?;
    let enabled: Vec<&Language> = settings.enabled().collect();
    // The address says its language, or it is looked for in the site's and in that of the request.
    let named = below_a_language(&settings, &enabled, path);
    let named = named.filter(|_| settings.resolution.url_prefix);
    let ways: Vec<(String, &str)> = match named {
        Some((language, rest)) => vec![(canonical::encode(&rest), language.code.as_str())],
        None => {
            let asked = parts.extensions.get::<RequestLanguage>();
            let asked = asked.map(|language| language.code.as_str());
            let codes = asked.into_iter().chain([settings.default.as_str()]);
            let codes: BTreeSet<&str> = codes.collect();
            codes
                .into_iter()
                .map(|code| (path.to_owned(), code))
                .collect()
        }
    };
    for (path, code) in ways {
        let there = asked(ctx, &principal, &path, code).await?;
        if shut(ctx, &rules, &principal, &there).is_some_and(|shut| shut.hidden) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `path` is where the page of an item is by its id, of any id.
fn is_item_page(ctx: &AppContext, path: &str) -> bool {
    let Some((base, id)) = path.rsplit_once('/') else {
        return false;
    };
    // The routes take any one segment there, however an id is written.
    let nil = Uuid::nil();
    let mut pages = ctx
        .paths
        .routed()
        .iter()
        .map(|page| page.internal_path(nil));
    let is_base = |page: String| {
        let page = page.strip_suffix(&nil.to_string()).map(str::to_owned);
        page.is_some_and(|page| page.trim_end_matches('/') == base)
    };
    !id.is_empty() && (base == crate::cards::PAGE_PREFIX || pages.any(is_base))
}

/// The answer the site gives where nothing is, after looking as long as it looks there.
async fn unknown(ctx: &AppContext, parts: &Parts, asked: &Asked, code: &str) -> Result<Response> {
    let looks = matches!(parts.method, Method::GET | Method::HEAD);
    // The pages of items by their ids are only looked at, whether there is one or not.
    if !looks && is_item_page(ctx, parts.uri.path()) {
        return Ok(StatusCode::METHOD_NOT_ALLOWED.into_response());
    }
    if let Some(path) = asked.paths.first() {
        ctx.paths.redirect_at_in(path, code).await?;
        super::links::looked_up(ctx, parts).await?;
    }
    Ok(crate::paths::resolve::closed())
}

/// Whether `principal` may see the unpublished items of `item`'s type: no rule closes an item to
/// them that does not keep out a role of theirs ([`restrict`] says the same).
fn sees_all_of(principal: &Principal, item: &Item) -> bool {
    principal.can(&crate::access::view_permission(
        item.entity_type.as_str(),
        false,
    ))
}

type Decided = std::result::Result<Option<Response>, HttpError>;

/// The answer in place of the page asked for, if it is closed. Every page is made on top of this.
fn decide<'a>(
    ctx: &'a AppContext,
    visit: &'a Visit,
    rules: &'a Rules,
    open: bool,
    parts: &'a mut Parts,
) -> Boxed<'a, Decided> {
    Box::pin(decided(ctx, visit, rules, open, parts))
}

async fn decided(
    ctx: &AppContext,
    visit: &Visit,
    rules: &Rules,
    open: bool,
    parts: &mut Parts,
) -> Decided {
    let principal = crate::principal::resolve(ctx, parts).await?;
    let roles = principal.roles.iter().map(AsRef::as_ref).collect();
    let rules = unpassed(ctx, visit, rules, is_staff(&principal), &roles).await?;
    if rules.is_empty() {
        return Ok(None);
    }
    if rules.iter().any(|(_, rule)| is_whole(&rule.scope)) {
        visit.bare.store(true, Ordering::Relaxed);
    }
    if open {
        return Ok(None);
    }
    let raw = parts.uri.path().to_owned();
    let language = parts.extensions.get::<RequestLanguage>().cloned();
    let code = language.map(|language| language.code).unwrap_or_default();
    let mut asked = asked(ctx, &principal, &raw, &code).await?;
    // Neither what a rule closes nor what it leaves open by what it is may tell of an item this
    // visitor would not find anyway: to them its address is any other.
    if let Some(item) = &asked.item
        && (rules.iter().any(|(_, rule)| !rule.except.is_empty())
            || shut(ctx, &rules, &principal, &asked).is_some())
        && !is_viewable(ctx, &principal, item).await?
    {
        asked.item = None;
        asked.home = false;
    }
    let Some(shut) = shut(ctx, &rules, &principal, &asked) else {
        return Ok(None);
    };
    let Some((plugin, rule)) = shut.by else {
        return Ok(Some(unknown(ctx, parts, &asked, &code).await?));
    };
    let to = match &rule.answer {
        GateAnswer::Page { path } => canonical::canonicalise(path),
        _ => None,
    };
    if let Some(to) = to {
        let there = self::asked(ctx, &principal, &canonical::encode(&to), &code).await?;
        // Closed as well: then no page is named, or two rules could send visitors in circles.
        if self::shut(ctx, &rules, &principal, &there).is_none() {
            let languages = ctx.languages.settings().await?;
            let to = canonical::encode(&to);
            let to = parts
                .extensions
                .get::<RequestLanguage>()
                .filter(|language| !language.prefix.is_empty())
                .map_or(to.clone(), |language| {
                    languages.localized_path(&language.code, &to)
                });
            let location = HeaderValue::from_str(&to).map_err(Error::internal)?;
            let mut response = StatusCode::FOUND.into_response();
            response.headers_mut().insert(LOCATION, location);
            return Ok(Some(response));
        }
    }
    // Only what everyone may see of an item without the rules is told of it.
    let teased = asked.item.as_ref().filter(|_| !shut.hidden);
    refuse(ctx, &principal, plugin, rule, teased, parts)
        .await
        .map(Some)
}

/// What is asked for at `raw`, as the routes see it.
async fn asked(ctx: &AppContext, principal: &Principal, raw: &str, code: &str) -> Result<Asked> {
    let path = canonical::canonicalise(raw);
    let item = item_at(ctx, principal, path.as_deref().unwrap_or(raw), code).await?;
    let paths = match path {
        Some(path) => addresses_of(ctx, &path).await?,
        None => Vec::new(),
    };
    let home = match &item {
        Some(item) => crate::paths::is_home(ctx, item.entity_type.as_str(), item.id).await?,
        None => false,
    };
    Ok(Asked { paths, item, home })
}

/// Whether `principal` could see `item`, and the translation shown of it, if it were not closed.
async fn is_viewable(ctx: &AppContext, principal: &Principal, item: &Item) -> Result<bool> {
    if item.entity_type.as_str() == crate::cards::CARD {
        let seen = ungated(crate::cards::seen(ctx, principal, item.id)).await?;
        return Ok(seen.is_some());
    }
    for id in BTreeSet::from([item.id, item.shown]) {
        let load = ctx
            .entity_access
            .load(principal, id, crate::Operation::View);
        match ungated(load).await {
            Ok(_) => {}
            Err(Error::NotFound(_) | Error::AccessDenied(_) | Error::Unauthenticated) => {
                return Ok(false);
            }
            Err(error) => return Err(error),
        }
    }
    Ok(true)
}

/// `text` as the value of a query.
fn query_value(text: &str) -> String {
    canonical::encode(text)
        .replace('&', "%26")
        .replace('+', "%2B")
        .replace('=', "%3D")
}

/// `document` with the ways in below it.
fn with_ways(document: &UiDocument, pass: Option<String>, sign_in: Option<&str>) -> UiDocument {
    let link = |message, href| UiNode::Link {
        text: corlith_i18n::Text::from(message).current(),
        href,
    };
    let mut document = document.clone();
    let pass = pass.map(|href| link(msg!("kernel-plugin-gate-password"), href));
    let sign_in = sign_in.map(|href| link(msg!("kernel-plugin-gate-sign-in"), href.to_owned()));
    document.body.extend(pass.into_iter().chain(sign_in));
    document
}

/// The page others see. A package's document is drawn like its public pages: its forms have their
/// tickets, and the package's own address, where they are sent, is not closed by its rules.
async fn refuse(
    ctx: &AppContext,
    principal: &Principal,
    plugin: &Identifier,
    rule: &GateRule,
    item: Option<&Item>,
    parts: &mut Parts,
) -> std::result::Result<Response, HttpError> {
    let original = parts.extensions.get::<axum::extract::OriginalUri>();
    let asked = original.map_or(&parts.uri, |original| &original.0);
    let asked = asked
        .path_and_query()
        .map_or("/", |asked| asked.as_str())
        .to_owned();
    let roles = principal.roles.iter().map(AsRef::as_ref).collect();
    let kept_out = is_kept_out(rule, &roles);
    let has_password = password(ctx, &Keys::of(ctx).await?, plugin, rule).await?;
    let pass = has_password.filter(|_| !kept_out).map(|_| {
        format!(
            "/login/pass/{plugin}/{}?to={}",
            rule.name,
            query_value(&asked)
        )
    });
    // Signing in helps where a role passes, or where only strangers are kept out.
    let sign_in = (principal.user_id().is_none() && (!rule.roles.is_empty() || kept_out))
        .then(|| format!("/login?to={}", query_value(&asked)));
    let (status, document, message, summary) = match &rule.answer {
        GateAnswer::Document { status, document } => {
            let status = match status {
                GateStatus::Soon => StatusCode::SERVICE_UNAVAILABLE,
                GateStatus::SignIn => StatusCode::UNAUTHORIZED,
                GateStatus::Refused => StatusCode::FORBIDDEN,
            };
            (status, Some(document), None, None)
        }
        GateAnswer::Teaser { message } => {
            let summary = match item {
                Some(item) => {
                    let meta = ctx.paths.store().metadata(item.id).await?;
                    let text = meta.map(|meta| meta.description).unwrap_or_default();
                    Some(json!({ "title": item.title, "text": text }))
                }
                None => None,
            };
            (StatusCode::FORBIDDEN, None, Some(message.as_str()), summary)
        }
        GateAnswer::Page { .. } | GateAnswer::NotFound => (StatusCode::FORBIDDEN, None, None, None),
    };
    let inertia = Inertia::from_request_parts(parts, ctx).await?;
    // A package that does not run draws nothing; what it closed stays closed.
    let runs = ctx.plugins.manager().running_manifest(plugin).is_some();
    let mut response = match document.filter(|_| runs) {
        Some(document) => {
            let document = with_ways(document, pass, sign_in.as_deref());
            crate::plugin_public::show_as(ctx, plugin, &asked, inertia, &document, status).await?
        }
        None => {
            let props = Props::new()
                .value("message", message)
                .value("summary", summary)
                .value("pass", pass)
                .value("sign_in", sign_in);
            let inertia = inertia.server_rendered().without_forms();
            inertia.render("Site/Closed", props).await?
        }
    };
    corlith_http::inertia::set_page_status(&mut response, status);
    if let Some(seconds) = retry_after(rule, ctx.clock.now()) {
        response
            .headers_mut()
            .insert(RETRY_AFTER, HeaderValue::from(seconds));
    }
    Ok(response)
}

/// After how many seconds to ask again: what the rule says, or until it ends.
fn retry_after(rule: &GateRule, now: DateTime<Utc>) -> Option<i64> {
    let said = i64::from(rule.retry_after?);
    let until = rule.scope.until.as_deref();
    let until = until.and_then(|until| DateTime::parse_from_rfc3339(until).ok());
    let left = until.map(|until| (until.with_timezone(&Utc) - now).num_seconds());
    let seconds = left.map_or(said, |left| Ord::min(left, said));
    Some(Ord::max(seconds, 1))
}

// ---------------------------------------------------------------------------------------
// The web API, which has no visit and so no pass: only a role opens anything there

/// The rules `principal` does not pass in the web API.
async fn against(ctx: &AppContext, principal: &Principal) -> Result<Rules> {
    let visit = Visit::default();
    let rules = rules_of(ctx, &visit).await?;
    let roles = principal.roles.iter().map(AsRef::as_ref).collect();
    unpassed(ctx, &visit, &rules, is_staff(principal), &roles).await
}

/// How the web API answers somebody.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Api {
    Open,
    Refused,
    /// As where nothing is.
    Unknown,
}

/// Whether the web API answers `principal`: not while the whole site is closed to them, whatever
/// is left open of it.
pub(crate) async fn admits_api(ctx: &AppContext, principal: &Principal) -> Result<Api> {
    let rules = against(ctx, principal).await?;
    let whole = rules.iter().find(|(_, rule)| is_whole(&rule.scope));
    Ok(match whole {
        None => Api::Open,
        Some((_, rule)) if rule.answer == GateAnswer::NotFound => Api::Unknown,
        Some(_) => Api::Refused,
    })
}

/// Whether the web API may tell `principal` what is at the site's address `path`.
pub(crate) async fn admits_path(
    ctx: &AppContext,
    principal: &Principal,
    path: &str,
) -> Result<bool> {
    let rules = against(ctx, principal).await?;
    if rules.is_empty() {
        return Ok(true);
    }
    is_open(ctx, principal, &rules, path).await
}

/// Whether the visitor of this request, `principal`, may see what card `id` shows, with the passes
/// they have: asked for its files, whose own addresses are always answered. Boxed: whoever serves
/// or lists files waits for it, deep below other futures.
pub(crate) fn admits_card<'a>(
    ctx: &'a AppContext,
    principal: &'a Principal,
    id: Uuid,
) -> std::pin::Pin<Box<dyn Future<Output = Result<bool>> + Send + 'a>> {
    Box::pin(card_admitted(ctx, principal, id))
}

async fn card_admitted(ctx: &AppContext, principal: &Principal, id: Uuid) -> Result<bool> {
    admits_visitor(ctx, principal, &crate::cards::page_path(id)).await
}

/// Whether the visitor of this request, `principal`, may open `path`, with the passes they have.
pub(crate) async fn admits_visitor(
    ctx: &AppContext,
    principal: &Principal,
    path: &str,
) -> Result<bool> {
    if UNGATED.try_with(|()| ()).is_ok() {
        return Ok(true);
    }
    let visit = here();
    let rules = rules_of(ctx, &visit).await?;
    let roles = principal.roles.iter().map(AsRef::as_ref).collect();
    let rules = unpassed(ctx, &visit, &rules, is_staff(principal), &roles).await?;
    if rules.is_empty() {
        return Ok(true);
    }
    is_open(ctx, principal, &rules, path).await
}

/// Whether none of `rules`, which `principal` does not pass, closes what is at `path`.
async fn is_open(
    ctx: &AppContext,
    principal: &Principal,
    rules: &Rules,
    path: &str,
) -> Result<bool> {
    let asked = asked(ctx, principal, path, "").await?;
    Ok(shut(ctx, rules, principal, &asked).is_none())
}

/// Those of `pages`, each a package's page or a listing's with its addresses, that no rule closes to
/// `principal`, who has no pass.
pub(crate) async fn open_addresses<T>(
    ctx: &AppContext,
    principal: &Principal,
    mut pages: Vec<(Vec<String>, T)>,
) -> Result<Vec<(Vec<String>, T)>> {
    let rules = against(ctx, principal).await?;
    if !rules.is_empty() {
        pages.retain(|(addresses, _)| {
            let paths = addresses
                .iter()
                .filter_map(|path| canonical::canonicalise(path))
                .collect();
            let there = Asked {
                paths,
                item: None,
                home: false,
            };
            shut(ctx, &rules, principal, &there).is_none()
        });
    }
    Ok(pages)
}

// ---------------------------------------------------------------------------------------
// Everything else that shows items

/// Keep closed items out of whatever lists or loads items for somebody. Held weakly: the
/// application holds the bus this is registered on.
pub(crate) fn watch(ctx: &AppContext) {
    let site = ctx.downgrade();
    ctx.hooks.register(
        EntityHook::RestrictQuery.name(),
        crate::module::KERNEL_PROVIDER,
        HookBus::DEFAULT_PRIORITY,
        handler_fn(move |payload: Value| {
            let site = site.clone();
            async move {
                let restrictions = match site.upgrade() {
                    Some(ctx) => restrict(&ctx, &payload).await?,
                    None => vec![Restriction::AnyOf(Vec::new())],
                };
                Ok(json!({ "restrictions": restrictions }))
            }
        }),
    );
}

async fn restrict(ctx: &AppContext, payload: &Value) -> Result<Vec<Restriction>> {
    let context = &payload["context"];
    // A plugin's own reads follow its capabilities; what has no context sees nothing anyway.
    if context["kind"] != "principal"
        || !ctx.plugins.any_installed()
        || UNGATED.try_with(|()| ()).is_ok()
    {
        return Ok(Vec::new());
    }
    let entity_type = payload["entity_type"].as_str().unwrap_or_default();
    let sees_unpublished = crate::access::view_permission(entity_type, false);
    let holds = |list: &Value, wanted: &str| {
        let mut list = list.as_array().into_iter().flatten();
        list.any(|value| value.as_str() == Some(wanted))
    };
    if context["admin"] == true || context["backstage"] == true {
        return Ok(Vec::new());
    }
    let visit = here();
    let rules = rules_of(ctx, &visit).await?;
    let roles = context["roles"].as_array().into_iter().flatten();
    let roles = roles.filter_map(Value::as_str).collect();
    let sees_all = holds(&context["permissions"], &sees_unpublished);
    let mut restrictions = Vec::new();
    let mut left = MAX_NAMED;
    for (_, rule) in unpassed(ctx, &visit, &rules, false, &roles).await? {
        // Whoever sees the unpublished ones sees what is closed, but where a role keeps them out.
        if sees_all && !is_kept_out(&rule, &roles) {
            continue;
        }
        let outside = outside_of(ctx, &rule, entity_type).await?;
        let Some(rest) = left.checked_sub(outside.size()) else {
            tracing::warn!("gate rules name too many items: all of the type are closed");
            return Ok(vec![Restriction::AnyOf(Vec::new())]);
        };
        left = rest;
        restrictions.push(outside);
    }
    Ok(restrictions)
}

/// Everything of `entity_type` that `rule` does not close.
async fn outside_of(ctx: &AppContext, rule: &GateRule, entity_type: &str) -> Result<Restriction> {
    let scope = &rule.scope;
    let mut closed = Vec::new();
    if let Some(subtype) = &scope.subtype {
        closed.push(Restriction::Subtypes(vec![Identifier::new(
            subtype.as_str(),
        )?]));
    }
    if let Some(item) = &scope.item {
        closed.push(Restriction::Ids(
            Uuid::parse_str(item).into_iter().collect(),
        ));
    }
    let top = scope.path.as_deref().filter(|path| *path != "/");
    if let Some(top) = top.and_then(canonical::canonicalise) {
        let ids = items_below(ctx, entity_type, &top).await?;
        if ids.len() as u64 > MAX_ITEMS {
            tracing::warn!(path = %top, "a gate rule closes too many items to name: all are closed");
        } else {
            closed.push(Restriction::Ids(ids));
        }
    }
    let mut open = vec![Restriction::Not(Box::new(Restriction::AllOf(closed)))];
    for (at, exception) in rule.except.iter().enumerate() {
        // Those by address are looked up together ([`open_tops`]).
        let known = |other: &GateException| other.path.is_some() && means_same(other, exception);
        if exception.path.is_some() && rule.except[..at].iter().any(known) {
            continue;
        }
        open.extend(left_open(ctx, rule, exception, entity_type).await?);
    }
    let open = Restriction::AnyOf(open);
    let GateAnswer::Page { path } = &rule.answer else {
        return Ok(open);
    };
    // The page others are sent to, in any language.
    let page = canonical::canonicalise(path).unwrap_or_default();
    let ids = items_at(ctx, entity_type, &page).await?;
    Ok(Restriction::AnyOf(vec![
        open,
        Restriction::Original(Box::new(Restriction::Ids(ids.clone()))),
        Restriction::Ids(ids),
    ]))
}

/// The items of `entity_type` that `open` leaves open of what `rule` closes, each with its
/// translations: [`excepted`], for lists. Nothing where that would be too many to name.
async fn left_open(
    ctx: &AppContext,
    rule: &GateRule,
    open: &GateException,
    entity_type: &str,
) -> Result<Option<Restriction>> {
    // By the original, as rules see an item.
    let mut is_it = vec![Restriction::Translation(false)];
    if let Some(subtype) = &open.subtype {
        is_it.push(Restriction::Subtypes(vec![Identifier::new(
            subtype.as_str(),
        )?]));
    }
    if let Some(item) = &open.item {
        is_it.push(Restriction::Ids(
            Uuid::parse_str(item).into_iter().collect(),
        ));
    }
    if open.path.is_some() {
        let mut ids = below_open_tops(ctx, rule, open, entity_type).await?;
        if entity_type == crate::CONTENT && opens_start(rule, open) {
            ids.extend(ctx.home_item().await?);
        }
        if ids.is_empty() {
            return Ok(None);
        }
        is_it.push(Restriction::Ids(ids));
    }
    let is_it = Restriction::AllOf(is_it);
    Ok(Some(Restriction::AnyOf(vec![
        is_it.clone(),
        Restriction::Original(Box::new(is_it)),
    ])))
}

/// The items of `entity_type` all of whose addresses that `rule` closes are below those `open`
/// leaves open. None where that would be too many to name.
async fn below_open_tops(
    ctx: &AppContext,
    rule: &GateRule,
    open: &GateException,
    entity_type: &str,
) -> Result<Vec<Uuid>> {
    let tops = open_tops(rule, open);
    let inside = tops.iter().map(|top| at_or_below(top)).reduce(Expr::or);
    let Some(inside) = inside else {
        return Ok(Vec::new());
    };
    let closed = rule.scope.path.as_deref().filter(|path| *path != "/");
    let closed = closed.and_then(canonical::canonicalise);
    // With an address the rule closes and the exception does not leave open.
    let mut elsewhere = Query::select();
    elsewhere
        .column("entity_id")
        .from(corlith_paths::schema::ALIASES)
        .and_where(Expr::col("entity_type").eq(entity_type))
        .and_where(inside.clone().not());
    if let Some(closed) = &closed {
        elsewhere.and_where(at_or_below(closed));
    }
    let inside = inside.and(Expr::col("entity_id").not_in_subquery(elsewhere));
    let ids = aliased(ctx, entity_type, inside).await?;
    if ids.len() as u64 > MAX_ITEMS {
        tracing::warn!(
            ?tops,
            "too many items to name are left open by address: lists have none"
        );
        return Ok(Vec::new());
    }
    Ok(ids)
}

async fn items_at(ctx: &AppContext, entity_type: &str, path: &str) -> Result<Vec<Uuid>> {
    let mut found = aliased(ctx, entity_type, Expr::col("path").eq(path)).await?;
    if path == crate::paths::HOME && entity_type == crate::CONTENT {
        found.extend(ctx.home_item().await?);
    }
    Ok(found)
}

async fn items_below(ctx: &AppContext, entity_type: &str, top: &str) -> Result<Vec<Uuid>> {
    aliased(ctx, entity_type, at_or_below(top)).await
}

/// Whether an alias is `top` or below it.
fn at_or_below(top: &str) -> Expr {
    // Text is compared byte by byte on every database, and `0` follows `/`.
    let below = Expr::col("path")
        .gte(format!("{top}/"))
        .and(Expr::col("path").lt(format!("{top}0")));
    Expr::col("path").eq(top).or(below)
}

async fn aliased(ctx: &AppContext, entity_type: &str, path: Expr) -> Result<Vec<Uuid>> {
    let rows: Vec<(Uuid,)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .distinct()
                .column("entity_id")
                .from(corlith_paths::schema::ALIASES)
                .and_where(Expr::col("entity_type").eq(entity_type))
                .and_where(path)
                .limit(MAX_ITEMS + 1)
                .to_owned(),
        )
        .await?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

// ---------------------------------------------------------------------------------------
// The password, and private links

/// The rule `name` of `plugin`, if it holds.
async fn rule(ctx: &AppContext, plugin: &str, name: &str) -> Result<(Identifier, GateRule)> {
    let rules = rules_of(ctx, &here()).await?;
    let found = rules
        .iter()
        .find(|(whose, rule)| whose.as_str() == plugin && rule.name == name);
    found.cloned().ok_or_else(|| Error::not_found("page"))
}

/// Where a visitor goes on: a page of this site, whatever `to` says.
fn onward(to: Option<&str>) -> String {
    let to = to.and_then(corlith_http::url::local_path).unwrap_or("/");
    corlith_http::url::in_ascii(to)
}

#[derive(Debug, Deserialize)]
pub(crate) struct Onward {
    to: Option<String>,
}

pub(crate) async fn ask(
    State(ctx): State<AppContext>,
    Path((plugin, name)): Path<(String, String)>,
    UrlQuery(query): UrlQuery<Onward>,
    inertia: Inertia,
) -> std::result::Result<Response, HttpError> {
    let (plugin, rule) = rule(&ctx, &plugin, &name).await?;
    if password(&ctx, &Keys::of(&ctx).await?, &plugin, &rule)
        .await?
        .is_none()
    {
        return Err(Error::not_found("page").into());
    }
    let props = Props::new()
        .value("action", format!("/login/pass/{plugin}/{name}"))
        .value("to", onward(query.to.as_deref()));
    inertia.render("Auth/Pass", props).await
}

#[derive(Debug, Deserialize)]
struct Try {
    password: String,
    #[serde(default)]
    to: Option<String>,
}

pub(crate) async fn check(
    State(ctx): State<AppContext>,
    Path((plugin, name)): Path<(String, String)>,
    inertia: Inertia,
    input: Input,
) -> std::result::Result<Response, HttpError> {
    let tried: Try = input.parse()?;
    let (plugin, rule) = rule(&ctx, &plugin, &name).await?;
    let visit = here();
    let tries = &ctx.visitors.0.tries;
    let whose = name_of(&plugin, &rule);
    if let Err(wait) = tries.admit(visit.client(), &whose, ctx.clock.monotonic()) {
        let seconds = wait.as_secs() + 1;
        return Err(Error::invalid(
            "password",
            msg!("kernel-plugin-gate-wait", seconds = seconds),
        )
        .into());
    }
    let keys = Keys::of(&ctx).await?;
    let right = password(&ctx, &keys, &plugin, &rule).await?;
    // Digests nobody outside can compute: how far they agree tells nothing of the password.
    let given = digest(&keys, &plugin, &rule, &tried.password);
    if right.as_ref() != Some(&given) {
        return Err(Error::invalid("password", msg!("kernel-plugin-gate-wrong")).into());
    }
    let (days, with_browser) = match rule.stay {
        None => (DAYS, false),
        Some(GateStay::Days(days)) => (i64::from(days), false),
        Some(GateStay::Browser) => (BROWSER_DAYS, true),
    };
    let pass = Pass {
        until: after(&ctx, TimeDelta::days(days)).as_datetime().timestamp(),
        how: How::Password(given),
        since: Some(ctx.clock.now().timestamp()),
    };
    give(&ctx, &visit, whose, pass, with_browser).await?;
    Ok(inertia.redirect(&onward(tried.to.as_deref())))
}

#[derive(Debug, Serialize, Deserialize)]
struct Link {
    plugin: Identifier,
    rule: String,
    until: i64,
    /// The rule's of [`LinkKeys`] when it was made.
    key: String,
}

/// An address that lets whoever opens it pass rule `name` of `plugin` for `days`, made by an
/// administrator.
pub async fn private_link(
    ctx: &AppContext,
    plugin: &Identifier,
    name: &str,
    days: i64,
) -> Result<String> {
    let (plugin, rule) = rule(ctx, plugin.as_str(), name).await?;
    if !rule.private_link {
        return Err(Error::not_found("page"));
    }
    if !(1..=MAX_LINK_DAYS).contains(&days) {
        let message = msg!("kernel-plugin-gate-days", max = MAX_LINK_DAYS);
        return Err(Error::invalid("days", message));
    }
    let key = match link_key(ctx, &plugin, name).await? {
        Some(key) => key,
        None => {
            // Another server may be making the first link at this moment: both take one key.
            let mut keys: LinkKeys =
                site::change(ctx, &plugin, LINKS_KIND, |keys: &mut LinkKeys| {
                    keys.entry(name.to_owned()).or_insert_with(fresh_key);
                })
                .await?;
            keys.remove(name).unwrap_or_default()
        }
    };
    let link = Link {
        key,
        rule: rule.name,
        until: after(ctx, TimeDelta::days(days)).as_datetime().timestamp(),
        plugin,
    };
    let token = Keys::of(ctx).await?.seal(LINK_PURPOSE, "", &link)?;
    Ok(format!("{}{LINK_ROUTE}?key={token}", ctx.paths.origin()))
}

/// End every private link made so far for rule `name` of `plugin`, and the passes gained with
/// them.
pub async fn end_links(ctx: &AppContext, plugin: &Identifier, name: &str) -> Result<()> {
    let (plugin, _) = rule(ctx, plugin.as_str(), name).await?;
    site::change(ctx, &plugin, LINKS_KIND, |keys: &mut LinkKeys| {
        keys.insert(name.to_owned(), fresh_key());
    })
    .await?;
    Ok(())
}

/// Every rule that holds, whatever the time, for the administrator.
pub async fn rules(ctx: &AppContext) -> Result<Vec<(Identifier, GateRule)>> {
    load(ctx).await
}

#[derive(Debug, Deserialize)]
pub(crate) struct Followed {
    #[serde(default)]
    key: String,
}

pub(crate) async fn follow(
    State(ctx): State<AppContext>,
    UrlQuery(followed): UrlQuery<Followed>,
    inertia: Inertia,
) -> std::result::Result<Response, HttpError> {
    let unknown = || Error::not_found("page");
    let link: Link = Keys::of(&ctx)
        .await?
        .open(LINK_PURPOSE, "", &followed.key)
        .ok_or_else(unknown)?;
    let (plugin, rule) = rule(&ctx, link.plugin.as_str(), &link.rule).await?;
    let now = ctx.clock.now().timestamp();
    let key = link_key(&ctx, &plugin, &rule.name).await?;
    if link.until <= now || key.as_ref() != Some(&link.key) || !rule.private_link {
        return Err(unknown().into());
    }
    let longest = after(&ctx, TimeDelta::days(DAYS)).as_datetime().timestamp();
    let pass = Pass {
        until: Ord::min(link.until, longest),
        how: How::Link(link.key),
        since: Some(now),
    };
    give(&ctx, &here(), name_of(&plugin, &rule), pass, false).await?;
    let item = rule
        .scope
        .item
        .as_ref()
        .map(|item| format!("/content/{item}"));
    let to = rule.scope.path.or(item).unwrap_or_else(|| "/".to_owned());
    Ok(inertia.redirect(&canonical::encode(&to)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_an_administrator_needs_stays_open() {
        for path in [
            "/admin",
            "/admin/plugins/coming_soon/disable",
            "/login",
            "/login/two-step",
            "/login/pass/a/b",
            "/sign-in-link",
            "/logout",
            "/forgot-password",
            "/reset-password",
            "/account",
            "/plugin-assets/a/1/x.png",
        ] {
            assert!(stays_open(path), "{path}");
        }
        for path in [
            "/",
            "/administration",
            "/content/x",
            "/plugins/shop/",
            "/search",
            "/api",
        ] {
            assert!(!stays_open(path), "{path}");
        }
    }

    #[test]
    fn a_visitor_goes_on_within_the_site_only() {
        assert_eq!(onward(Some("/a?b=c")), "/a?b=c");
        for bad in [
            "//evil.example",
            "https://evil.example",
            "/\\evil.example",
            "",
            "/a\nb",
        ] {
            assert_eq!(onward(Some(bad)), "/", "{bad}");
        }
        assert_eq!(query_value("/a?b=c&d=e+f"), "/a%3Fb%3Dc%26d%3De%2Bf");
    }

    #[test]
    fn tries_are_limited_by_client_network_and_rule() {
        let client = |text: &str| ClientKey::from_ip(text.parse().expect("an address"));
        let now = Duration::from_secs(1_000);
        let tries = Tries::default();
        let admitted = |address: &str, rule: &str| {
            let admitted = (0..100).filter(|_| tries.admit(client(address), rule, now).is_ok());
            u32::try_from(admitted.count()).expect("few")
        };
        // One client, then others of its network, whatever rule they try.
        let mut network = 0;
        for host in 1..=10 {
            let one = admitted(&format!("203.0.113.{host}"), "a/x");
            assert!(one <= TRIES_PER_MINUTE);
            network += one;
        }
        assert_eq!(network, TRIES_PER_NETWORK);
        assert_eq!(admitted("203.0.113.99", "a/other"), 0);
        // Another network has its own, until the rule has had enough of all.
        let mut all = network;
        for net in 0..100 {
            all += admitted(&format!("198.51.{net}.1"), "a/x");
        }
        assert_eq!(all, TRIES_PER_RULE);
        assert_eq!(admitted("192.0.2.1", "a/other"), TRIES_PER_MINUTE);
        let later = now + Duration::from_secs(60);
        assert!(tries.admit(client("192.0.2.9"), "a/x", later).is_ok());
    }

    #[test]
    fn a_rule_means_the_address_without_a_language() {
        let mut settings = LanguageSettings::default();
        let rule = |path: &str, page: &str| GateRule {
            scope: GateScope {
                path: Some(path.to_owned()),
                ..GateScope::default()
            },
            answer: GateAnswer::Page {
                path: page.to_owned(),
            },
            ..GateRule::new("a", GateAnswer::NotFound)
        };
        let before = rule("/pt-br/search", "/pt-br/join");
        assert_eq!(with_languages(before.clone(), &settings), before);
        // The language is added later.
        settings.languages.push(Language {
            code: "pt-BR".into(),
            name: "Português".into(),
            direction: crate::language::Direction::Ltr,
            enabled: true,
            prefix: None,
            domain: None,
        });
        assert_eq!(with_languages(before, &settings), rule("/search", ""));
        let mut open = rule("/", "/join");
        open.except = ["/pt-br/news", "/news"]
            .map(|path| GateException {
                path: Some(path.to_owned()),
                ..GateException::default()
            })
            .into();
        let open = with_languages(open, &settings).except;
        assert_eq!(open.len(), 1, "what a language took over is not left open");
        assert_eq!(open[0].path.as_deref(), Some("/news"));
        let front = with_languages(rule("/PT-BR/", "/join"), &settings);
        assert!(is_whole(&front.scope) && front.answer == rule("/", "/join").answer);
        let other = rule("/pt-brazil", "/pt");
        assert_eq!(with_languages(other.clone(), &settings), other);
        // What sends nobody anywhere is no page: nothing is open for it.
        assert_eq!(canonical::canonicalise(""), None);
    }

    #[test]
    fn a_path_is_below_another_by_segments() {
        assert!(is_below("/members", "/members") && is_below("/members/a", "/members"));
        assert!(is_below("/x", "/") && !is_below("/membership", "/members"));
    }
}
