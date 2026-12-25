//! What a manifest declares since interface 0.3: collections of records, schedules, pieces,
//! public routes and webhooks. [`Declared`] is the part of it the capability broker holds a
//! call against: a collection, route or secret the manifest does not name does not exist for
//! the plugin, whatever it is granted.

use std::collections::{BTreeMap, BTreeSet};

use corlith_core::{Error, Identifier, Result, Text, ValidationErrors, msg};
use croner::parser::CronParser;
use serde::{Deserialize, Serialize};

use crate::capability::{Capability, HostName};
use crate::interface::InterfaceVersion;
use crate::manifest::{
    ConfigField, ConfigType, Manifest, Method, Route, check_route_path, mount_for, text,
};
use crate::outside::Connection;
use crate::packages::FilterSpec;
use crate::records::{Collection, is_name};

/// Most collections, schedules or pieces one manifest may declare.
pub const MAX_DECLARED: usize = 32;
/// Most signature headers a webhook route may ask for.
pub const MAX_SIGNATURE_HEADERS: usize = 8;
/// The setting listing the roles `account-grant` may give: a `list` without a default, so it
/// is empty until an administrator fills it in.
pub const GRANTABLE_ROLES: &str = "grantable_roles";

/// Who a route is for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Audience {
    /// Administrators and editors: drawn in the administration area, always with a
    /// permission.
    #[default]
    Admin,
    /// Everyone, signed in or not: drawn in the site's theme.
    Public,
}

impl Audience {
    pub fn is_admin(&self) -> bool {
        *self == Self::Admin
    }
}

/// One `[[schedules]]` entry: `handle-job(name, {})` at these times.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    pub name: String,
    /// `15m`, `2h` or `1d`: at least five minutes, at most 31 days.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every: Option<String>,
    /// Five fields (minute, hour, day, month, weekday) in the site's time zone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cron: Option<String>,
}

impl Schedule {
    /// `every` in seconds, if it is given and valid.
    pub fn every_secs(&self) -> Option<u64> {
        let every = self.every.as_deref()?;
        let unit = match every.bytes().last()? {
            b'm' => 60,
            b'h' => 60 * 60,
            b'd' => 24 * 60 * 60,
            _ => return None,
        };
        let count = &every[..every.len() - 1];
        if count.is_empty() || count.len() > 5 || !count.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let seconds = count.parse::<u64>().ok()? * unit;
        (5 * 60..=31 * 24 * 60 * 60)
            .contains(&seconds)
            .then_some(seconds)
    }

    fn is_valid(&self) -> bool {
        is_name(&self.name)
            && match (&self.every, &self.cron) {
                (Some(_), None) => self.every_secs().is_some(),
                (None, Some(cron)) => {
                    cron.len() <= 100
                        && cron.split_ascii_whitespace().count() == 5
                        && !cron.chars().any(char::is_control)
                        && CronParser::new().parse(cron).is_ok()
                }
                _ => false,
            }
    }

    /// The times as the manifest writes them.
    fn when(&self) -> &str {
        self.every
            .as_deref()
            .or(self.cron.as_deref())
            .unwrap_or_default()
    }
}

/// What a manifest may declare without the consent screen having to spell it out: the screen
/// folds these, and still counts them. Public routes and schedules do act by themselves, for
/// everybody and at their times; they stand here because the fold's own line says how many
/// addresses are open and where, and because the capability `jobs` is ticked for the other. The
/// rest stays inside the package, or does nothing until an editor, an administrator or another
/// package that was granted the call uses it. Everything not named here, and so everything new,
/// is shown.
const ROUTINE: &[&str] = &[
    "plugin-declares-records",
    "plugin-declares-records-for",
    "plugin-declares-personal",
    "plugin-declares-personal-id",
    "plugin-declares-personal-by-hook",
    "plugin-declares-personal-hooks",
    "plugin-declares-not-personal",
    "plugin-declares-schedule",
    "plugin-declares-public",
    "plugin-declares-public-permission",
    "plugin-declares-piece",
    "plugin-declares-piece-uncached",
    "plugin-declares-action",
    "plugin-declares-action-any",
    "plugin-declares-filter",
    "plugin-declares-slot",
];

/// Whether `declaration` (of [`Manifest::declarations`]) must be read before deciding.
pub fn is_notable(declaration: &Text) -> bool {
    declaration
        .as_message()
        .is_none_or(|message| !ROUTINE.contains(&message.id.as_str()))
}

/// Whether what a piece shows may be kept with the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PieceCache {
    /// The same for every visitor: cached with the page until the plugin's records or
    /// settings change.
    Page,
    /// Built for each request: pages showing it are not cached.
    None,
}

/// One `[[pieces]]` entry: something an editor places in a zone or in content, drawn from
/// the reply to the plugin's own hook `<id>.piece`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Piece {
    pub name: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// What the editor fills in when placing it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<Identifier, ConfigField>,
    pub cache: PieceCache,
    /// Whether it hears the headings of the item its page shows (`page.outline`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outline: bool,
}

/// What the broker needs to know of a manifest.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Declared {
    pub collections: BTreeMap<String, Collection>,
    pub routes: Vec<Route>,
    /// The settings of type `secret`.
    pub secrets: BTreeSet<String>,
    /// The packages it may call, where they are in range.
    pub packages: BTreeMap<Identifier, semver::VersionReq>,
    /// Its own filters.
    pub filters: Vec<FilterSpec>,
    /// The settings of type `list` or `text`: what an administrator may have typed addresses
    /// into.
    pub lists: BTreeSet<String>,
    /// The settings of type `host`.
    pub hosts: BTreeSet<String>,
    pub connections: Vec<Connection>,
    /// Whose guest ids it uses, if not its own.
    pub guest_scope: Option<Identifier>,
}

impl Declared {
    /// Whether `path` (relative to the mount, perhaps with a query) is answered by a public
    /// route for `method` that is not a webhook.
    pub fn has_public_route(&self, method: Method, path: &str) -> bool {
        let path = path.split('?').next().unwrap_or_default();
        self.routes.iter().any(|route| {
            !route.audience.is_admin() && !route.webhook && route.matches(method, path)
        })
    }
}

/// Request headers a webhook route may not ask for: what carries a visitor's or the site's
/// credentials, says where a request came from, or is the host's own.
fn is_signature_header(name: &str) -> bool {
    const REFUSED: &[&str] = &[
        "host",
        "origin",
        "referer",
        "user-agent",
        "forwarded",
        "via",
        "connection",
        "upgrade",
        "transfer-encoding",
        "te",
    ];
    const REFUSED_PARTS: &[&str] = &["cookie", "csrf", "xsrf", "authorization", "forwarded"];
    const REFUSED_PREFIXES: &[&str] = &["proxy-", "sec-", "content-", "cf-", "x-inertia"];
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !REFUSED.contains(&name)
        && !REFUSED_PARTS.iter().any(|part| name.contains(part))
        && !REFUSED_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
        && !name.ends_with("-ip")
}

fn placeholders(path: &str) -> BTreeSet<&str> {
    path.split('/')
        .filter(|segment| segment.starts_with('{'))
        .collect()
}

/// A site path a route may be mounted at: written like a route path behind one `/`, its
/// first segment fixed and not one of the host's.
fn is_mount(mount: &str, route: &str) -> bool {
    let Some(path) = mount.strip_prefix('/') else {
        return false;
    };
    let first = path.split('/').next().unwrap_or_default();
    check_route_path(path).is_ok()
        && !first.is_empty()
        && !first.starts_with('{')
        && !["admin", "plugins", "api"].contains(&first)
        && placeholders(path) == placeholders(route)
        && path.matches('{').count() == route.matches('{').count()
}

impl Manifest {
    /// What the broker holds the plugin's calls against.
    pub fn declared(&self) -> Declared {
        Declared {
            collections: self.records.clone(),
            routes: self.routes.clone(),
            secrets: self
                .config
                .iter()
                .filter(|(_, field)| field.kind == ConfigType::Secret)
                .map(|(key, _)| key.to_string())
                .collect(),
            packages: self
                .optional_dependencies
                .iter()
                .chain(&self.dependencies)
                .map(|(id, range)| (id.clone(), range.clone()))
                .collect(),
            filters: self.filters.clone(),
            lists: self
                .config
                .iter()
                .filter(|(_, field)| matches!(field.kind, ConfigType::List | ConfigType::Text))
                .map(|(key, _)| key.to_string())
                .collect(),
            hosts: self
                .config
                .iter()
                .filter(|(_, field)| field.kind == ConfigType::Host)
                .map(|(key, _)| key.to_string())
                .collect(),
            connections: self.connections.clone(),
            guest_scope: self.guest_scope.clone(),
        }
    }

    /// One sentence for the consent screen about each thing the manifest declares that a
    /// capability alone does not tell: what it keeps and for how long, when it runs, which
    /// addresses it opens to everyone, what editors can place.
    pub fn declarations(&self) -> Vec<Text> {
        let mut out: Vec<Text> = Vec::new();
        for (name, collection) in &self.records {
            out.push(match collection.retain_days {
                Some(days) => msg!(
                    "plugin-declares-records-for",
                    collection = name.as_str(),
                    days = days
                )
                .into(),
                None => msg!("plugin-declares-records", collection = name.as_str()).into(),
            });
            if let Some(field) = &collection.personal {
                out.push(
                    msg!(
                        "plugin-declares-personal",
                        collection = name.as_str(),
                        field = field.as_str()
                    )
                    .into(),
                );
            }
            if let Some(field) = &collection.personal_id {
                out.push(
                    msg!(
                        "plugin-declares-personal-id",
                        collection = name.as_str(),
                        field = field.as_str()
                    )
                    .into(),
                );
            }
            if collection.personal_by_hook {
                out.push(
                    msg!(
                        "plugin-declares-personal-by-hook",
                        collection = name.as_str()
                    )
                    .into(),
                );
            }
            if let Some(why) = &collection.not_personal {
                out.push(
                    msg!(
                        "plugin-declares-not-personal",
                        collection = name.as_str(),
                        why = why.as_str()
                    )
                    .into(),
                );
            }
        }
        for name in self.silent_collections() {
            out.push(msg!("plugin-declares-personal-unsaid", collection = name).into());
        }
        if self.answers_personal() {
            out.push(msg!("plugin-declares-personal-hooks").into());
        } else if self.takes_personal_data() && self.capabilities.contains(&Capability::Kv) {
            out.push(msg!("plugin-declares-personal-kv-unsaid").into());
        }
        for schedule in &self.schedules {
            out.push(
                msg!(
                    "plugin-declares-schedule",
                    name = schedule.name.as_str(),
                    when = schedule.when()
                )
                .into(),
            );
        }
        for route in self.routes.iter().filter(|r| !r.audience.is_admin()) {
            let own = format!("{}{}", mount_for(&self.id), route.path);
            let path = route.mount.as_deref().unwrap_or(&own);
            let method = route.method.as_str();
            out.push(if route.webhook {
                msg!("plugin-declares-webhook", path = path).into()
            } else if route.permission.is_empty() {
                msg!("plugin-declares-public", method = method, path = path).into()
            } else {
                msg!(
                    "plugin-declares-public-permission",
                    method = method,
                    path = path,
                    permission = route.permission.as_str()
                )
                .into()
            });
        }
        for piece in &self.pieces {
            let title = piece.title.as_str();
            out.push(match piece.cache {
                PieceCache::Page => msg!("plugin-declares-piece", title = title).into(),
                PieceCache::None => msg!("plugin-declares-piece-uncached", title = title).into(),
            });
        }
        self.package_declarations(&mut out);
        self.content_declarations(&mut out);
        self.public_declarations(&mut out);
        self.admin_declarations(&mut out);
        self.outside_declarations(&mut out);
        for field in self.config.values() {
            if field.kind == ConfigType::Secret {
                out.push(msg!("plugin-declares-secret", title = field.title.as_str()).into());
            }
        }
        out
    }

    /// Whether data about people can reach it: from a form or service that sends to one of its
    /// public addresses, or through a capability that tells it of accounts or visitors.
    pub fn takes_personal_data(&self) -> bool {
        self.routes
            .iter()
            .any(|route| !route.audience.is_admin() && route.method != Method::Get)
            || !self.account_pages.is_empty()
            || self.capabilities.iter().any(|capability| {
                matches!(
                    capability,
                    Capability::VisitorRead
                        | Capability::VisitorContact
                        | Capability::VisitorGuest
                        | Capability::VisitorReturning
                        | Capability::ClientAddress
                        | Capability::ClientSignals
                        | Capability::Uploads
                        | Capability::FilesGrant
                        | Capability::Consent
                        | Capability::CardsVisible
                        | Capability::AccountsSignIn
                        | Capability::AccountsRoles
                        | Capability::AccountsObserve
                        | Capability::AccountsAsk
                )
            })
    }

    /// The collections that do not say whom their records are about although data about people
    /// can reach the package. Which of them it goes to only the package knows, so each must say.
    pub fn silent_collections(&self) -> Vec<&str> {
        if !self.takes_personal_data() {
            return Vec::new();
        }
        self.records
            .iter()
            .filter(|(_, collection)| !collection.says_whom())
            .map(|(name, _)| name.as_str())
            .collect()
    }

    /// Its own hook `which` ([`crate::personal::EXPORT`] or [`crate::personal::ERASE`]), if it
    /// handles it.
    pub fn personal_hook(&self, which: &str) -> Option<String> {
        let name = format!("{}.{which}", self.id);
        self.hooks
            .iter()
            .any(|hook| hook.name == name)
            .then_some(name)
    }

    /// Whether it tells and erases what its key/value store holds about a person.
    pub fn answers_personal(&self) -> bool {
        [crate::personal::EXPORT, crate::personal::ERASE]
            .iter()
            .all(|which| self.personal_hook(which).is_some())
    }

    /// Refuse a package that leaves open whom its data is about: what `corlith plugin verify`
    /// asks beyond what an installation does.
    pub fn check_personal(&self) -> Result<()> {
        let mut errors = ValidationErrors::new();
        for name in self.silent_collections() {
            errors.add("records", msg!("plugin-personal-unsaid", collection = name));
        }
        let hooks = [crate::personal::EXPORT, crate::personal::ERASE]
            .iter()
            .filter(|which| self.personal_hook(which).is_some())
            .count();
        let by_hook = self.records.iter().filter(|(_, c)| c.personal_by_hook);
        for (name, _) in by_hook.filter(|_| hooks < 2) {
            errors.add(
                "records",
                msg!(
                    "plugin-personal-by-hook-needs-hooks",
                    collection = name.as_str(),
                    id = self.id.as_str()
                ),
            );
        }
        if hooks == 1 {
            errors.add(
                "hooks",
                msg!("plugin-personal-hooks", id = self.id.as_str()),
            );
        }
        errors.into_result()
    }

    /// What `self` declares that `old` did not (or declared otherwise), for the upgrade gate.
    pub(crate) fn declared_since(&self, old: &Self) -> Vec<String> {
        let mut changes = Vec::new();
        for (name, collection) in &self.records {
            let widened = old.records.get(name).is_none_or(|before| {
                before.personal != collection.personal
                    || before.personal_id != collection.personal_id
                    || before.personal_by_hook != collection.personal_by_hook
                    || before.not_personal != collection.not_personal
                    || before.retain_days != collection.retain_days
            });
            if widened {
                changes.push(format!("records `{name}`"));
            }
        }
        for schedule in &self.schedules {
            if !old.schedules.contains(schedule) {
                changes.push(format!("schedule `{}`", schedule.name));
            }
        }
        for piece in &self.pieces {
            let known = old
                .pieces
                .iter()
                .any(|before| before.name == piece.name && before.cache == piece.cache);
            if !known {
                changes.push(format!("piece `{}`", piece.name));
            }
        }
        for (key, field) in &self.config {
            let was_secret = old
                .config
                .get(key)
                .is_some_and(|before| before.kind == ConfigType::Secret);
            if field.kind == ConfigType::Secret && !was_secret {
                changes.push(format!("secret setting `{key}`"));
            }
        }
        self.packages_since(old, &mut changes);
        self.content_since(old, &mut changes);
        self.public_since(old, &mut changes);
        self.admin_since(old, &mut changes);
        self.outside_since(old, &mut changes);
        changes
    }

    /// The sections that came with the additions from the checklists, and whether the manifest
    /// uses each: none is for a theme or an older interface version.
    pub(crate) fn extension_sections(&self) -> Vec<(&'static str, bool)> {
        vec![
            ("actions", !self.actions.is_empty()),
            ("filters", !self.filters.is_empty()),
            ("filter_handlers", !self.filter_handlers.is_empty()),
            ("slots", !self.slots.is_empty()),
            ("content_types", !self.content_types.is_empty()),
            ("account_pages", !self.account_pages.is_empty()),
            ("panels", !self.panels.is_empty()),
            ("connections", !self.connections.is_empty()),
            ("cards", !self.cards.is_empty()),
            ("list_columns", !self.list_columns.is_empty()),
            ("list_actions", !self.list_actions.is_empty()),
            ("measures", !self.measures.is_empty()),
            ("redirect_rules", !self.redirect_rules.is_empty()),
            ("guest_scope", self.guest_scope.is_some()),
            ("guest_moved", self.guest_moved.is_some()),
            ("main_page", self.main_page.is_some()),
            (
                "optional_dependencies",
                !self.optional_dependencies.is_empty(),
            ),
        ]
    }

    /// Everything 0.3 added needs `api_version = "0.3"`: an older host would not know what
    /// the manifest asks for, and an older component cannot use it.
    pub(crate) fn validate_since(&self, errors: &mut ValidationErrors) {
        let Ok(version) = InterfaceVersion::parse(&self.api_version) else {
            return;
        };
        let mut refuse = |field: &str, what: String| {
            errors.add(
                field,
                msg!(
                    "plugin-needs-interface",
                    what = what,
                    version = InterfaceVersion::V0_3.api_version()
                ),
            );
        };
        if version >= InterfaceVersion::V0_3 {
            return;
        }
        for capability in self.capabilities.iter().filter(|c| c.since() > version) {
            refuse("capabilities", capability.to_string());
        }
        for (field, declared) in [
            ("records", !self.records.is_empty()),
            ("schedules", !self.schedules.is_empty()),
            ("pieces", !self.pieces.is_empty()),
        ]
        .into_iter()
        .chain(self.extension_sections())
        {
            if declared {
                refuse(field, field.to_owned());
            }
        }
        if self.routes.iter().any(Route::is_new) {
            refuse("routes", "audience".to_owned());
        }
        if self.config.values().any(|field| field.kind.is_new()) {
            refuse(
                "config",
                "secret, choice, text, list, colour, size, position, icon, rich_text, account, host, look"
                    .to_owned(),
            );
        }
    }

    pub(crate) fn validate_records(&self, errors: &mut ValidationErrors) {
        self.needs(
            errors,
            "records",
            !self.records.is_empty(),
            &Capability::Records,
        );
        for (name, collection) in &self.records {
            let mut problems = collection.problems();
            if !is_name(name) {
                problems.push("not a collection name".to_owned());
            }
            if let Some(why) = &collection.not_personal {
                text(errors, "records", why, 1000, true);
            }
            for why in problems {
                errors.add(
                    "records",
                    msg!(
                        "plugin-collection-invalid",
                        collection = name.as_str(),
                        why = why
                    ),
                );
            }
        }
        count(errors, "records", self.records.len());
    }

    pub(crate) fn validate_schedules(&self, errors: &mut ValidationErrors) {
        self.needs(
            errors,
            "schedules",
            !self.schedules.is_empty(),
            &Capability::Jobs,
        );
        let mut seen = BTreeSet::new();
        for schedule in &self.schedules {
            if !schedule.is_valid() {
                errors.add(
                    "schedules",
                    msg!("plugin-schedule-invalid", name = schedule.name.as_str()),
                );
            }
            if !seen.insert(schedule.name.as_str()) {
                errors.add(
                    "schedules",
                    msg!("plugin-declared-twice", name = schedule.name.as_str()),
                );
            }
        }
        count(errors, "schedules", self.schedules.len());
    }

    pub(crate) fn validate_pieces(&self, errors: &mut ValidationErrors) {
        self.needs(
            errors,
            "pieces",
            !self.pieces.is_empty(),
            &Capability::PagePieces,
        );
        let hook = format!("{}.piece", self.id);
        let answers = self
            .hooks
            .iter()
            .any(|subscription| subscription.name == hook);
        // Before 0.3 the hook alone put pieces on pages, for the placements a theme or an
        // administrator made; now it is a power of its own.
        let new = InterfaceVersion::parse(&self.api_version)
            .is_ok_and(|version| version >= InterfaceVersion::V0_3);
        self.needs(errors, "hooks", new && answers, &Capability::PagePieces);
        if !self.pieces.is_empty() && !answers {
            errors.add("pieces", msg!("plugin-pieces-need-hook", hook = hook));
        }
        let mut seen = BTreeSet::new();
        for piece in &self.pieces {
            if !is_name(&piece.name) {
                errors.add(
                    "pieces",
                    msg!("plugin-piece-name", name = piece.name.as_str()),
                );
            }
            if !seen.insert(piece.name.as_str()) {
                errors.add(
                    "pieces",
                    msg!("plugin-declared-twice", name = piece.name.as_str()),
                );
            }
            text(errors, "pieces", &piece.title, 200, true);
            text(errors, "pieces", &piece.description, 2_000, false);
            validate_fields(errors, "pieces", &piece.settings);
            // A placement is content: exported, shown to every editor, kept in revisions.
            if piece
                .settings
                .values()
                .any(|field| field.kind == ConfigType::Secret)
            {
                errors.add(
                    "pieces",
                    msg!("plugin-piece-secret", name = piece.name.as_str()),
                );
            }
        }
        count(errors, "pieces", self.pieces.len());
    }

    /// The rules of public, mounted and webhook routes (paths and permissions are checked
    /// with every other route's).
    pub(crate) fn validate_public_routes(&self, errors: &mut ValidationErrors) {
        let mut mounts: Vec<Vec<&str>> = Vec::new();
        for route in &self.routes {
            macro_rules! refuse {
                ($id:literal) => {
                    errors.add(
                        "routes",
                        msg!(
                            $id,
                            method = route.method.as_str(),
                            path = route.path.as_str()
                        ),
                    )
                };
            }
            if let Some(mount) = &route.mount {
                if route.audience.is_admin() || route.method != Method::Get || route.webhook {
                    refuse!("plugin-route-mount-public");
                }
                if !is_mount(mount, &route.path) {
                    refuse!("plugin-route-mount-invalid");
                }
                // `/a/{x}` and `/a/{y}` are the same address.
                let shape = mount
                    .split('/')
                    .map(|segment| {
                        if segment.starts_with('{') {
                            "{}"
                        } else {
                            segment
                        }
                    })
                    .collect();
                if mounts.contains(&shape) {
                    refuse!("plugin-route-mount-twice");
                }
                mounts.push(shape);
            }
            if route.webhook
                && (route.audience.is_admin()
                    || route.method != Method::Post
                    || !route.permission.is_empty())
            {
                refuse!("plugin-route-webhook-public");
            }
            let public = !route.audience.is_admin() && !route.webhook;
            if route.challenge && !(public && route.method == Method::Post) {
                refuse!("plugin-route-challenge-public");
            }
            if route.signed_in && !public {
                refuse!("plugin-route-signed-in-public");
            }
            let mut names = BTreeSet::new();
            let headers = &route.signature_headers;
            if (!headers.is_empty() && !route.webhook)
                || headers.len() > MAX_SIGNATURE_HEADERS
                || !headers
                    .iter()
                    .all(|name| is_signature_header(name) && names.insert(name))
            {
                refuse!("plugin-route-signature-headers");
            }
        }
    }

    pub(crate) fn validate_grantable_roles(&self, errors: &mut ValidationErrors) {
        if !self.capabilities.contains(&Capability::AccountsRoles) {
            return;
        }
        let declared = self.config.iter().any(|(key, field)| {
            key.as_str() == GRANTABLE_ROLES
                && field.kind == ConfigType::List
                && field.default.is_none()
        });
        if !declared {
            errors.add(
                "config",
                msg!("plugin-roles-need-setting", key = GRANTABLE_ROLES),
            );
        }
    }

    pub(crate) fn needs(
        &self,
        errors: &mut ValidationErrors,
        field: &str,
        used: bool,
        capability: &Capability,
    ) {
        if used && !self.capabilities.contains(capability) {
            errors.add(
                field,
                msg!(
                    "plugin-declaration-needs-capability",
                    capability = capability.to_string()
                ),
            );
        }
    }
}

/// One entry of a section that cannot be as it is.
pub(crate) fn refuse(errors: &mut ValidationErrors, section: &str, name: &str, why: &str) {
    errors.add(
        section,
        msg!(
            "plugin-section-invalid",
            section = section,
            name = name,
            why = why
        ),
    );
}

pub(crate) fn count(errors: &mut ValidationErrors, field: &str, len: usize) {
    if len > MAX_DECLARED {
        errors.add(field, msg!("plugin-declared-count", max = MAX_DECLARED));
    }
}

/// The rules of a table of settings: the plugin's own, or one piece's.
pub(crate) fn validate_fields(
    errors: &mut ValidationErrors,
    at: &str,
    fields: &BTreeMap<Identifier, ConfigField>,
) {
    for (key, field) in fields {
        text(errors, at, &field.title, 200, true);
        text(errors, at, &field.description, 2_000, false);
        let mut seen = BTreeSet::new();
        let options_ok = if field.kind == ConfigType::Choice {
            (1..=100).contains(&field.options.len())
                && field.options.iter().all(|option| {
                    crate::services::check_line("an option", option, true).is_ok()
                        && seen.insert(option)
                })
        } else {
            field.options.is_empty()
        };
        if !options_ok {
            errors.add(at, msg!("plugin-config-options", key = key.as_str()));
        }
        // A secret in the package is no secret: everyone who has the package has it.
        if field.kind == ConfigType::Secret && field.default.is_some() {
            errors.add(at, msg!("plugin-config-secret-default", key = key.as_str()));
        } else if let Some(default) = &field.default
            && (!field.accepts(default) || field.kind == ConfigType::Host)
        {
            errors.add(at, msg!("plugin-config-default-type", key = key.as_str()));
        }
    }
    if fields.len() > 64 {
        errors.add(at, msg!("plugin-config-entries-count", max = 64));
    }
}

/// Where a reply to a `POST` may send the visitor: an `https://` address whose host is exactly
/// one the plugin holds [`Capability::Redirect`] for.
pub(crate) fn check_location(
    location: &str,
    granted: &BTreeSet<Capability>,
) -> corlith_core::Result<()> {
    let refused = || Error::plugin("a plugin may not send visitors to this address");
    let url = reqwest::Url::parse(location).map_err(|_| refused())?;
    let host = url
        .domain()
        .and_then(|domain| HostName::new(domain).ok())
        .ok_or_else(refused)?;
    // The text must already be what the parser makes of it, so the browser cannot read
    // another host out of it than the one checked here.
    let plain = location.len() <= 4_096
        && location.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
        && location
            .strip_prefix("https://")
            .and_then(|rest| rest.strip_prefix(host.as_str()))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?']));
    if plain && url.scheme() == "https" && granted.contains(&Capability::Redirect(host)) {
        Ok(())
    } else {
        Err(refused())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = r#"
        id = "shop"
        name = "Shop"
        version = "1.0.0"
        api_version = "0.3"
        capabilities = ["records", "jobs", "page:pieces", "accounts:roles", "config:read"]

        [[hooks]]
        name = "shop.piece"

        [[permissions]]
        id = "plugin.shop.manage"
        title = "Manage"

        [records.orders]
        indexes = { email = "text", total = "integer", at = "time" }
        unique = ["email"]
        retain_days = 90
        personal = "email"

        [[schedules]]
        name = "tidy"
        every = "15m"

        [[schedules]]
        name = "report"
        cron = "0 6 * * 1"

        [[pieces]]
        name = "cart"
        title = "Cart"
        cache = "none"
        [pieces.settings.style]
        type = "choice"
        title = "Style"
        options = ["small", "large"]

        [[routes]]
        method = "GET"
        path = "orders"
        permission = "plugin.shop.manage"

        [[routes]]
        method = "GET"
        path = "item/{slug}"
        audience = "public"
        mount = "/shop/{slug}"

        [[routes]]
        method = "POST"
        path = "paid"
        audience = "public"
        webhook = true
        signature_headers = ["stripe-signature"]

        [config.grantable_roles]
        type = "list"
        title = "Roles"

        [config.api_key]
        type = "secret"
        title = "API key"
    "#;

    fn parse(toml: &str) -> corlith_core::Result<Manifest> {
        Manifest::parse(toml.as_bytes())
    }

    fn with(replace: &str, by: &str) -> String {
        assert!(BASE.contains(replace), "fixture lacks {replace:?}");
        BASE.replacen(replace, by, 1)
    }

    fn refused(toml: &str, needle: &str) {
        let error = parse(toml).expect_err(needle).to_string();
        assert!(error.contains(needle), "{error:?} lacks {needle:?}");
    }

    #[test]
    fn everything_new_is_accepted_and_round_trips() {
        let manifest = parse(BASE).expect("valid");
        assert_eq!(manifest.schedules[0].every_secs(), Some(900));
        assert_eq!(manifest.schedules[1].every_secs(), None);
        assert!(manifest.external_route_permissions().is_empty());
        let json = serde_json::to_string(&manifest).expect("serialises");
        assert_eq!(
            serde_json::from_str::<Manifest>(&json).expect("parses"),
            manifest
        );
        let declared = manifest.declared();
        assert_eq!(declared.secrets, BTreeSet::from(["api_key".to_owned()]));
        assert!(declared.has_public_route(Method::Get, "item/red-shoe?x=1"));
        for (method, path, why) in [
            (Method::Get, "orders", "an admin route"),
            (Method::Post, "paid", "a webhook"),
            (Method::Post, "item/x", "another method"),
            (Method::Get, "nothing", "no route"),
        ] {
            assert!(!declared.has_public_route(method, path), "{why}");
        }
    }

    #[test]
    fn older_interface_versions_have_none_of_it() {
        for version in ["0.2", "0.1"] {
            let error = parse(&with("\"0.3\"", &format!("\"{version}\"")))
                .expect_err("too old")
                .to_string();
            for what in [
                "`records`",
                "`schedules`",
                "`pieces`",
                "`audience`",
                "`secret, ",
            ] {
                assert!(error.contains(what), "{version}: {error} lacks {what}");
            }
        }
    }

    #[test]
    fn every_section_needs_its_capability() {
        for capability in ["records", "jobs", "page:pieces"] {
            refused(
                &with(&format!("\"{capability}\", "), ""),
                &format!("needs the `{capability}` capability"),
            );
        }
        // The hook alone is a piece too.
        let hook_only = "id = \"x\"\nname = \"X\"\nversion = \"1.0.0\"\napi_version = \"0.3\"\n\
                         [[hooks]]\nname = \"x.piece\"";
        refused(hook_only, "needs the `page:pieces` capability");
        parse(&hook_only.replace("0.3", "0.2")).expect("older plugins keep the hook");
    }

    #[test]
    fn collections_are_checked() {
        refused(
            &with("[records.orders]", "[records.Orders]"),
            "not a collection name",
        );
        refused(&with("\"integer\"", "\"money\""), "manifest");
        refused(
            &with("unique = [\"email\"]", "unique = [\"name\"]"),
            "not an index",
        );
        refused(
            &with("personal = \"email\"", "personal = \"total\""),
            "orders",
        );
        refused(&with("retain_days = 90", "retain_days = 0"), "orders");
        refused(
            &with(
                "personal = \"email\"",
                "not_personal = \"Nobody\\u202e is named.\"",
            ),
            "control",
        );
        refused(&with("retain_days = 90", "retention = 90"), "unknown field");
    }

    #[test]
    fn schedules_are_checked() {
        for bad in [
            "every = \"1m\"",
            "every = \"32d\"",
            "every = \"15\"",
            "every = \"m\"",
            "every = \"-5m\"",
            "every = \"99999999999999999999m\"",
            "every = \"15é\"",
            "every = \"\"",
            "cron = \"* * * * * *\"",
            "cron = \"61 * * * *\"",
            "cron = \"@daily\"",
            "every = \"15m\"\ncron = \"0 6 * * 1\"",
            "",
        ] {
            refused(&with("every = \"15m\"", bad), "schedule `tidy`");
        }
        refused(
            &with("name = \"report\"", "name = \"tidy\""),
            "declared twice",
        );
        refused(
            &with("name = \"tidy\"", "name = \"Tidy Up\""),
            "schedule `Tidy Up`",
        );
    }

    #[test]
    fn pieces_are_checked() {
        refused(
            &with("name = \"shop.piece\"", "name = \"shop.other\""),
            "shop.piece",
        );
        refused(&with("name = \"cart\"", "name = \"Cart!\""), "`Cart!`");
        refused(&with("cache = \"none\"", "cache = \"forever\""), "manifest");
        refused(&with("cache = \"none\"", ""), "manifest");
        refused(&with("options = [\"small\", \"large\"]", ""), "options");
        refused(
            &with("type = \"choice\"", "type = \"secret\"")
                .replace("options = [\"small\", \"large\"]", ""),
            "secret",
        );
    }

    #[test]
    fn settings_of_the_new_types_are_checked() {
        let config = |field: &str| with("type = \"secret\"", field);
        refused(
            &config("type = \"secret\"\ndefault = \"hunter2\""),
            "secret",
        );
        refused(&config("type = \"text\"\noptions = [\"a\"]"), "options");
        refused(
            &config("type = \"choice\"\noptions = [\"a\", \"a\"]"),
            "options",
        );
        refused(
            &config("type = \"choice\"\noptions = [\"a\"]\ndefault = \"b\""),
            "default",
        );
        refused(&config("type = \"list\"\ndefault = [1]"), "default");
        parse(&config(
            "type = \"choice\"\noptions = [\"a\"]\ndefault = \"a\"",
        ))
        .expect("valid");
        parse(&config("type = \"list\"\ndefault = [\"a\", \"b\"]")).expect("valid");
        parse(&config("type = \"text\"\ndefault = \"a\\nb\"")).expect("valid");
    }

    #[test]
    fn roles_need_an_administrators_list() {
        let setting = "[config.grantable_roles]\n        type = \"list\"";
        refused(
            &with(setting, "[config.roles]\n        type = \"list\""),
            "grantable_roles",
        );
        refused(
            &with(
                setting,
                "[config.grantable_roles]\n        type = \"string\"",
            ),
            "grantable_roles",
        );
        // The plugin cannot fill in the list itself.
        refused(
            &with(
                setting,
                &format!("{setting}\n        default = [\"editor\"]"),
            ),
            "grantable_roles",
        );
    }

    #[test]
    fn public_routes_mounts_and_webhooks_are_checked() {
        let mount = |mount: &str| with("mount = \"/shop/{slug}\"", &format!("mount = \"{mount}\""));
        for bad in [
            "shop/{slug}",
            "/",
            "//evil.example/{slug}",
            "/{slug}",
            "/admin/{slug}",
            "/plugins/{slug}",
            "/shop",
            "/shop/{other}",
            "/shop/{slug}/{slug}",
            "/shop/../{slug}",
            "/shop/{slug}/",
        ] {
            refused(&mount(bad), "site path");
        }
        refused(
            &with(
                "audience = \"public\"\n        mount",
                "permission = \"plugin.shop.manage\"\n        mount",
            ),
            "public GET",
        );
        refused(
            &with("audience = \"public\"\n        mount", "mount"),
            "permission",
        );
        let second = "[[routes]]\n        method = \"GET\"\n        path = \"b/{id}\"\n        \
                      audience = \"public\"\n        mount = \"/shop/{id}\"\n\n        [config.api_key]";
        refused(&with("[config.api_key]", second), "another route");
        refused(
            &with(
                "audience = \"public\"\n        webhook",
                "permission = \"plugin.shop.manage\"\n        webhook",
            ),
            "webhook",
        );
        refused(
            &with(
                "webhook = true",
                "webhook = true\n        permission = \"plugin.shop.manage\"",
            ),
            "webhook",
        );
        refused(&with("webhook = true", ""), "signature");
        refused(
            &with("audience = \"public\"", "audience = \"everyone\""),
            "manifest",
        );
        for bad in [
            "cookie",
            "authorization",
            "proxy-authorization",
            "x-csrf-token",
            "x-xsrf-token",
            "x-forwarded-for",
            "forwarded",
            "x-real-ip",
            "cf-connecting-ip",
            "user-agent",
            "host",
            "Stripe-Signature",
            "a b",
            "",
        ] {
            refused(
                &with("[\"stripe-signature\"]", &format!("[\"{bad}\"]")),
                "signature",
            );
        }
        refused(
            &with("[\"stripe-signature\"]", "[\"x-sig\", \"x-sig\"]"),
            "signature",
        );
    }

    #[test]
    fn themes_declare_none_of_it() {
        let theme = BASE.replacen("api_version", "kind = \"theme\"\n        api_version", 1);
        refused(&theme, "theme");
    }

    #[test]
    fn the_consent_screen_says_what_is_declared() {
        let manifest = parse(BASE).expect("valid");
        let said: Vec<String> = manifest
            .declarations()
            .iter()
            .map(ToString::to_string)
            .collect();
        for needle in [
            "orders",
            "90",
            "email",
            "tidy",
            "15m",
            "0 6 * * 1",
            "/shop/{slug}",
            "/plugins/shop/paid",
            "Cart",
            "API key",
        ] {
            assert!(
                said.iter().any(|s| s.contains(needle)),
                "{needle} not in {said:?}"
            );
        }
        assert!(
            !said.iter().any(|s| s.contains("/plugins/shop/orders")),
            "{said:?}"
        );
    }

    /// What reaches outside, asks for a secret, or cannot be answered for is shown unasked, and
    /// so is any sentence nobody has sorted yet.
    #[test]
    fn what_matters_for_the_decision_is_notable() {
        let notable = |manifest: &Manifest| -> String {
            let said = manifest.declarations();
            let kept = said.iter().filter(|text| is_notable(text));
            kept.map(|text| format!("{text}\n")).collect()
        };
        let shop = notable(&parse(BASE).expect("valid"));
        assert!(shop.contains("/plugins/shop/paid") && shop.contains("API key"));
        assert!(
            !shop.contains("tidy") && !shop.contains("/shop/{slug}"),
            "{shop}"
        );
        let silent = parse(&with("personal = \"email\"", "")).expect("still a package");
        assert!(notable(&silent).contains("does not say"));
        assert!(is_notable(&Text::plain("anything")));
        assert!(is_notable(
            &corlith_core::Message::new("plugin-declares-tomorrow").into()
        ));
        // The list names sentences there are.
        for id in ROUTINE {
            let text: Text = corlith_core::Message::new(*id).into();
            assert_ne!(text.as_str(), *id);
        }
    }

    #[test]
    fn a_package_that_hears_of_people_says_whom_its_records_are_about() {
        let personal = "personal = \"email\"";
        parse(BASE).expect("valid").check_personal().expect("says");
        let silent = parse(&with(personal, "")).expect("still a package");
        assert_eq!(silent.silent_collections(), ["orders"]);
        let refusal = silent.check_personal().expect_err("refused").to_string();
        assert!(refusal.contains("orders"), "{refusal}");
        let said = |manifest: &Manifest| -> String {
            let lines = manifest.declarations();
            lines.iter().map(|line| format!("{line}\n")).collect()
        };
        assert!(said(&silent).contains("does not say"), "{}", said(&silent));
        for says in [
            "personal_id = \"email\"",
            "not_personal = \"Counts seats, not who sits.\"",
        ] {
            let manifest = parse(&with(personal, says)).expect("valid");
            manifest.check_personal().expect(says);
        }
        let sentence = parse(&with(
            personal,
            "not_personal = \"Counts seats, not who sits.\"",
        ));
        assert!(said(&sentence.expect("valid")).contains("Counts seats, not who sits."));

        // What nobody can send to, and what hears of nobody, has nothing to say.
        let quiet = "id = \"q\"\nname = \"Q\"\nversion = \"1.0.0\"\napi_version = \"0.3\"\n\
                     capabilities = [\"records\", CAP]\n[records.a]\n";
        let of = |cap: &str| parse(&quiet.replace("CAP", cap)).expect(cap);
        of("\"log\"").check_personal().expect("nobody");
        for capability in [
            "uploads",
            "visitor:guest",
            "visitor:contact",
            "client:address",
        ] {
            let refused = of(&format!("\"{capability}\"")).check_personal();
            assert!(refused.is_err(), "{capability}");
        }
        let form = "[[routes]]\nmethod = \"POST\"\npath = \"send\"\naudience = \"public\"\n";
        let sent = parse(&format!("{}{form}", quiet.replace("CAP", "\"log\""))).expect("valid");
        assert!(sent.check_personal().is_err());
        // "My hooks know" needs both, whoever may send it something.
        let by_hook = quiet
            .replace("CAP", "\"log\"")
            .replace("[records.a]\n", "[records.a]\npersonal_by_hook = true\n");
        let hooks = |which: &[&str]| -> String {
            let hook = |which| format!("[[hooks]]\nname = \"q.{which}\"\n");
            which.iter().map(hook).collect()
        };
        for which in [&[][..], &["personal_export"], &["personal_erase"]] {
            let lacking = parse(&format!("{by_hook}{}", hooks(which))).expect("valid");
            let refusal = lacking.check_personal().expect_err("refused").to_string();
            assert!(refusal.contains("collection `a`"), "{which:?}: {refusal}");
        }
        let both = hooks(&["personal_export", "personal_erase"]);
        let knows = parse(&format!("{by_hook}{both}{form}")).expect("valid");
        knows.check_personal().expect("its hooks know");
        assert!(said(&knows).contains("finds itself"), "{}", said(&knows));

        // One of the two hooks is half an answer.
        let hook = "[[hooks]]\nname = \"q.personal_erase\"\n";
        let half = parse(&format!("{}{hook}", quiet.replace("CAP", "\"kv\""))).expect("valid");
        assert!(
            half.check_personal()
                .expect_err("half")
                .to_string()
                .contains("q.personal_export")
        );
    }

    #[test]
    fn upgrades_that_declare_more_are_noticed() {
        let manifest = parse(BASE).expect("valid");
        assert!(manifest.declared_since(&manifest).is_empty());
        for (toml, what) in [
            (with("personal = \"email\"", ""), "records `orders`"),
            (with("retain_days = 90", ""), "records `orders`"),
            (
                with(
                    "personal = \"email\"",
                    "personal = \"email\"\npersonal_id = \"email\"",
                ),
                "records `orders`",
            ),
            (
                with("every = \"15m\"", "every = \"30m\""),
                "schedule `tidy`",
            ),
            (with("name = \"cart\"", "name = \"basket\""), "piece `cart`"),
            (
                with("type = \"secret\"", "type = \"text\""),
                "secret setting `api_key`",
            ),
        ] {
            let old = parse(&toml).expect(what);
            assert_eq!(manifest.declared_since(&old), [what]);
        }
    }

    #[test]
    fn locations_name_exactly_a_granted_host() {
        let granted = BTreeSet::from([
            "redirect:pay.example.com".parse().expect("valid"),
            "http:fetch:api.example.com".parse().expect("valid"),
        ]);
        for good in [
            "https://pay.example.com",
            "https://pay.example.com/checkout?id=1",
            "https://pay.example.com?id=1",
        ] {
            check_location(good, &granted).expect(good);
        }
        for bad in [
            "http://pay.example.com/",
            "https://api.example.com/",
            "https://pay.example.com.evil.example/",
            "https://evil.example/https://pay.example.com",
            "https://user@pay.example.com/",
            "https://pay.example.com@evil.example/",
            "https://pay.example.com:8443/",
            "https://pay.example.com\\@evil.example/",
            "https://PAY.example.com/",
            "https:/pay.example.com/",
            "//pay.example.com/",
            "/admin",
            "javascript:alert(1)",
            "https://pay.example.com/a b",
            "https://pay.example.com/\r\nset-cookie: a=b",
            "https://127.0.0.1/",
            "",
        ] {
            assert!(check_location(bad, &granted).is_err(), "{bad}");
        }
        assert!(check_location("https://pay.example.com/", &BTreeSet::new()).is_err());
    }
}
