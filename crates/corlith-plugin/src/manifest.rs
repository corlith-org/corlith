//! `plugin.toml`: the complete, static registration of a plugin.
//!
//! Everything a plugin will ever register (hooks, routes, permissions) and every
//! capability it may use is declared here so an administrator can review it before any
//! code runs. Parsing is strict: unknown keys are errors, and [`Manifest::parse`] validates
//! the cross-field rules (permission prefixes, route paths, route permissions).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use corlith_core::permission::is_valid_permission_id;
use corlith_core::{Error, Identifier, Permission, Result, ValidationErrors, msg};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::admin_features::{Card, ListAction, ListColumn, Panel};
use crate::capability::Capability;
use crate::content::ContentType;
use crate::declared::{Audience, Piece, Schedule, validate_fields};
use crate::declared_packages::{FilterHandlerSpec, Slot};
use crate::declared_public::AccountPage;
use crate::interface::InterfaceVersion;
use crate::outside::Connection;
use crate::packages::{ActionSpec, FilterSpec};
use crate::records::Collection;
use crate::visitors::{Measure, RedirectRule};

/// Plugin API versions this host can run, newest first (see [`InterfaceVersion`]). A
/// manifest naming anything else is refused.
pub const SUPPORTED_API_VERSIONS: &[&str] = &["0.3", "0.2", "0.1"];
/// Most packages one manifest may depend on.
pub const MAX_DEPENDENCIES: usize = 32;
/// Largest accepted `plugin.toml`.
pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;
const MAX_ENTRIES: usize = 64;
/// Longest plugin id: hosts namespace plugin data as `plugin_<id>`, which must itself be an
/// identifier.
pub const MAX_ID_LEN: usize = Identifier::MAX_LEN - "plugin_".len();
const MAX_SHORT_TEXT: usize = 200;
const MAX_LONG_TEXT: usize = 2_000;
const MAX_ROUTE_SEGMENTS: usize = 8;
const MAX_ROUTE_LEN: usize = 200;
/// Hook priorities are clamped to this range so a plugin cannot jump ahead of core.
pub const PRIORITY_RANGE: std::ops::RangeInclusive<i32> = -1_000..=1_000;

/// A parsed and validated `plugin.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Unique id; also the plugin's namespace (`kv`, config, permission prefix, mount).
    pub id: Identifier,
    /// Human-readable name.
    pub name: String,
    pub version: semver::Version,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub license: String,
    /// One of [`SUPPORTED_API_VERSIONS`].
    pub api_version: String,
    /// Requested capabilities. All of them must be granted for the plugin to start.
    #[serde(default)]
    pub capabilities: Vec<Capability>,
    #[serde(default)]
    pub hooks: Vec<HookSubscription>,
    #[serde(default)]
    pub routes: Vec<Route>,
    #[serde(default)]
    pub permissions: Vec<PermissionSpec>,
    /// Optional schema of the plugin's configuration subtree.
    #[serde(default)]
    pub config: BTreeMap<Identifier, ConfigField>,
    /// The plugin's collections of records (`[records.<collection>]`; needs `records`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub records: BTreeMap<String, Collection>,
    /// Jobs the host runs at set times (`[[schedules]]`; needs `jobs`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedules: Vec<Schedule>,
    /// Pieces an editor can place (`[[pieces]]`; needs `page:pieces`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pieces: Vec<Piece>,
    /// What the package does when another one, or the host, asks (`[[actions]]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ActionSpec>,
    /// Values other packages may change in turn (`[[filters]]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<FilterSpec>,
    /// Filters of other packages this one answers (`[[filter_handlers]]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filter_handlers: Vec<FilterHandlerSpec>,
    /// Pieces of other packages its documents may show (`[[slots]]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<Slot>,
    /// Content types it brings (`[[content_types]]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub content_types: Vec<ContentType>,
    /// Accounts of the site at other services (`[[connections]]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connections: Vec<Connection>,
    /// Beside the content form (`[[panels]]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panels: Vec<Panel>,
    /// On the dashboard (`[[cards]]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cards: Vec<Card>,
    /// In the content list (`[[list_columns]]`, `[[list_actions]]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub list_columns: Vec<ListColumn>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub list_actions: Vec<ListAction>,
    /// Pages in a signed-in visitor's own area (`[[account_pages]]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub account_pages: Vec<AccountPage>,
    /// What the site's own script counts for it (`[[measures]]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub measures: Vec<Measure>,
    /// Where missing pages lead (`[[redirect_rules]]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub redirect_rules: Vec<RedirectRule>,
    /// The page the administration's menu leads to, as a route's path, named there by the route's
    /// `title`. Without it: the route `""`, by the package's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_page: Option<String>,
    /// The dependency whose guest ids it shares.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guest_scope: Option<Identifier>,
    /// The action the host calls when a guest signs in: `{guest, account}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guest_moved: Option<String>,
    /// Packages this one works with where they are there, with semver ranges. They keep
    /// nothing from being enabled; a call to one that does not run, or is out of range, is
    /// `unavailable`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub optional_dependencies: BTreeMap<Identifier, semver::VersionReq>,
    /// Packages this one needs, with semver ranges: `dependencies = { other = "^1.2" }`.
    /// A package enables only while every dependency is installed, enabled and in range.
    /// Dependencies grant no authority: a dependent still talks to its dependency only
    /// through hooks and, since 0.3, the actions and filters it declares.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dependencies: BTreeMap<Identifier, semver::VersionReq>,
    /// Declares the plugin security-critical even beyond what its hooks make it (a plugin
    /// subscribing to restriction hooks — `access`, `restrict_query`, `validate`,
    /// `before_delete`, or altering entity hooks — with the authority to influence them is
    /// security-critical anyway; there is no opt-out). The review says so, and an install
    /// policy may stage its upgrades ([`crate::manager::InstallGate`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub security_critical: bool,
    /// What the package is: a plugin (the default: a WebAssembly component) or a theme
    /// (data only: no component, no capabilities, hooks, routes, permissions, settings or
    /// dependencies; see `corlith_theme`).
    #[serde(default, skip_serializing_if = "PackageKind::is_plugin")]
    pub kind: PackageKind,
    /// A theme's declaration (`[theme]`); only, and always, in a theme package.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<corlith_theme::ThemeSpec>,
    /// Interface catalogues, by language: `catalogues = { fr = "locales/fr.ftl" }`, paths of
    /// the package's assets. Each is a Fluent catalogue whose message ids start with
    /// `pkg-<id>-`, checked when the package is read ([`crate::package::Package`]): it
    /// translates the package's own texts (permission titles and descriptions, a theme's
    /// setting labels), never Corlith's.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub catalogues: BTreeMap<String, String>,
}

/// Most catalogues (languages) a package may ship.
pub const MAX_CATALOGUES: usize = 32;

/// The kinds of package. Both are signed, installed, reviewed, staged, activated and rolled
/// back by the same [`crate::manager::PluginManager`]; only a plugin runs code.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PackageKind {
    #[default]
    Plugin,
    Theme,
}

impl PackageKind {
    pub fn is_plugin(&self) -> bool {
        *self == PackageKind::Plugin
    }

    pub fn as_str(self) -> &'static str {
        match self {
            PackageKind::Plugin => "plugin",
            PackageKind::Theme => "theme",
        }
    }
}

/// A hook the plugin handles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HookSubscription {
    pub name: String,
    /// Lower runs first; within [`PRIORITY_RANGE`].
    #[serde(default)]
    pub priority: i32,
}

/// HTTP methods a plugin route may answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }

    pub fn parse(method: &str) -> Option<Self> {
        Some(match method {
            "GET" => Self::Get,
            "POST" => Self::Post,
            "PUT" => Self::Put,
            "PATCH" => Self::Patch,
            "DELETE" => Self::Delete,
            _ => return None,
        })
    }
}

impl fmt::Display for Method {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A route mounted by the host at `/plugins/<id>/<path>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawRoute")]
pub struct Route {
    pub method: Method,
    /// Relative path: `""` (the mount itself), `items`, `items/{id}`.
    pub path: String,
    /// Permission the visitor needs; declared by this plugin or an existing core one. Empty
    /// only for a public route open to everyone.
    pub permission: String,
    #[serde(skip_serializing_if = "Audience::is_admin")]
    pub audience: Audience,
    /// Site path a public `GET` route is also served at (`/events/{slug}`); an administrator
    /// may choose another.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mount: Option<String>,
    /// Called by another service: a public `POST` without CSRF protection that answers only
    /// a status and a short text.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub webhook: bool,
    /// The request headers a webhook needs to check who called (lower case).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub signature_headers: Vec<String>,
    /// The host tells people from machines before the plugin sees the request (a public
    /// `POST` route).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub challenge: bool,
    /// A public route for signed-in visitors only: the host turns everyone else away.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub signed_in: bool,
    /// What the administration calls the page (an `admin` `GET` route without placeholders).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// A route as written: only a public one may leave its permission out.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRoute {
    method: Method,
    path: String,
    permission: Option<String>,
    #[serde(default)]
    audience: Audience,
    mount: Option<String>,
    #[serde(default)]
    webhook: bool,
    #[serde(default)]
    signature_headers: Vec<String>,
    #[serde(default)]
    challenge: bool,
    #[serde(default)]
    signed_in: bool,
    title: Option<String>,
}

impl TryFrom<RawRoute> for Route {
    type Error = &'static str;

    fn try_from(raw: RawRoute) -> std::result::Result<Self, Self::Error> {
        if raw.permission.is_none() && raw.audience.is_admin() {
            return Err("missing field `permission`");
        }
        Ok(Self {
            method: raw.method,
            path: raw.path,
            permission: raw.permission.unwrap_or_default(),
            audience: raw.audience,
            mount: raw.mount,
            webhook: raw.webhook,
            signature_headers: raw.signature_headers,
            challenge: raw.challenge,
            signed_in: raw.signed_in,
            title: raw.title,
        })
    }
}

impl Route {
    /// A route of the administration area.
    pub fn admin(method: Method, path: impl Into<String>, permission: impl Into<String>) -> Self {
        Self {
            method,
            path: path.into(),
            permission: permission.into(),
            audience: Audience::Admin,
            mount: None,
            webhook: false,
            signature_headers: Vec::new(),
            challenge: false,
            signed_in: false,
            title: None,
        }
    }

    /// Whether it uses anything interface 0.3 added.
    pub(crate) fn is_new(&self) -> bool {
        !self.audience.is_admin()
            || self.mount.is_some()
            || self.webhook
            || !self.signature_headers.is_empty()
            || self.challenge
            || self.signed_in
            || self.title.is_some()
    }

    /// Whether `other` serves the same to the same people: what a page is called changes
    /// nothing an administrator agreed to.
    pub(crate) fn serves_as(&self, other: &Self) -> bool {
        let untitled = |route: &Self| Self {
            title: None,
            ..route.clone()
        };
        untitled(self) == untitled(other)
    }

    /// Whether it can be linked as it is: a page of the administration, at one address.
    pub fn is_page(&self) -> bool {
        self.audience.is_admin() && self.method == Method::Get && !self.path.contains('{')
    }

    /// Whether this route answers `method` on the (relative) `path`.
    pub fn matches(&self, method: Method, path: &str) -> bool {
        if self.method != method {
            return false;
        }
        if self.path.is_empty() || path.is_empty() {
            return self.path.is_empty() && path.is_empty();
        }
        let pattern: Vec<&str> = self.path.split('/').collect();
        let actual: Vec<&str> = path.split('/').collect();
        pattern.len() == actual.len()
            && pattern.iter().zip(&actual).all(|(pattern, actual)| {
                if pattern.starts_with('{') {
                    is_param_value(actual)
                } else {
                    pattern == actual
                }
            })
    }

    /// The `{name}` placeholder values of a `path` this route [`matches`](Self::matches),
    /// in route order.
    pub fn params(&self, path: &str) -> Vec<(String, String)> {
        if self.path.is_empty() {
            return Vec::new();
        }
        self.path
            .split('/')
            .zip(path.split('/'))
            .filter_map(|(pattern, actual)| {
                let name = pattern.strip_prefix('{')?.strip_suffix('}')?;
                Some((name.to_owned(), actual.to_owned()))
            })
            .collect()
    }
}

/// A permission the plugin declares; its id must start with `plugin.<id>.`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PermissionSpec {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub restricted: bool,
}

/// Type of one configuration value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConfigType {
    String,
    Integer,
    Number,
    Boolean,
    /// Text sealed at rest, never shown again, exported or logged.
    Secret,
    /// One of the field's `options`.
    Choice,
    /// Text of several lines.
    Text,
    /// Lines of text.
    List,
    /// `#rrggbb`; the host holds it to a contrast text can be read at.
    Colour,
    /// One of [`SIZES`](crate::admin::SIZES).
    Size,
    /// One of [`POSITIONS`](crate::admin::POSITIONS).
    Position,
    /// The name of an icon.
    Icon,
    /// Text with the simple marks of a `rich_text` node.
    #[serde(rename = "rich_text")]
    RichText,
    /// An account, chosen by an administrator who may list accounts; the value is its id.
    Account,
    /// A host name for `configured-fetch`. No default: an administrator types it.
    Host,
    /// How a form is drawn, as text ([`FormLook::code`](crate::ui::FormLook::code)).
    Look,
}

impl ConfigType {
    /// Whether interface 0.3 added it.
    pub(crate) fn is_new(self) -> bool {
        !matches!(
            self,
            Self::String | Self::Integer | Self::Number | Self::Boolean
        )
    }
}

/// Largest text setting, and most lines of a list.
pub const MAX_CONFIG_TEXT_BYTES: usize = 20_000;
pub const MAX_CONFIG_LIST: usize = 200;

/// One entry of the plugin's configuration schema.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigField {
    #[serde(rename = "type")]
    pub kind: ConfigType,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub default: Option<Value>,
    /// What a `choice` chooses from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
}

impl ConfigField {
    /// Whether `value` has this field's type.
    pub fn accepts(&self, value: &Value) -> bool {
        match self.kind {
            ConfigType::String => value.is_string(),
            ConfigType::Integer => value.is_i64() || value.is_u64(),
            ConfigType::Number => value.is_number(),
            ConfigType::Boolean => value.is_boolean(),
            ConfigType::Secret => value
                .as_str()
                .is_some_and(|text| !text.is_empty() && text.len() <= MAX_CONFIG_TEXT_BYTES),
            ConfigType::Choice => value
                .as_str()
                .is_some_and(|text| self.options.iter().any(|option| option == text)),
            ConfigType::Text => value
                .as_str()
                .is_some_and(|text| text.len() <= MAX_CONFIG_TEXT_BYTES),
            ConfigType::Colour => value.as_str().is_some_and(crate::admin::is_colour),
            ConfigType::Size => value
                .as_str()
                .is_some_and(|size| crate::admin::SIZES.contains(&size)),
            ConfigType::Position => value
                .as_str()
                .is_some_and(|position| crate::admin::POSITIONS.contains(&position)),
            ConfigType::Icon => value.as_str().is_some_and(crate::admin::is_icon),
            ConfigType::RichText => value.as_str().is_some_and(|text| {
                text.len() <= MAX_CONFIG_TEXT_BYTES
                    && !text.chars().any(|c| c.is_control() && c != '\n')
            }),
            ConfigType::Host => value
                .as_str()
                .is_some_and(|host| crate::capability::HostName::new(host).is_ok()),
            ConfigType::Look => value
                .as_str()
                .is_some_and(|code| crate::ui::FormLook::from_code(code).is_some()),
            ConfigType::Account => value
                .as_str()
                .is_some_and(|id| crate::services::check_key("the account", id).is_ok()),
            ConfigType::List => value.as_array().is_some_and(|lines| {
                lines.len() <= MAX_CONFIG_LIST
                    && lines.iter().all(|line| {
                        line.as_str().is_some_and(|line| {
                            crate::services::check_line("a line", line, true).is_ok()
                        })
                    })
            }),
        }
    }
}

impl Manifest {
    /// A plugin of the current interface version that declares nothing, named by its id.
    pub fn new(id: Identifier, version: semver::Version) -> Self {
        Self {
            name: id.to_string(),
            id,
            version,
            description: String::new(),
            author: String::new(),
            license: String::new(),
            api_version: InterfaceVersion::CURRENT.api_version().to_owned(),
            capabilities: Vec::new(),
            hooks: Vec::new(),
            routes: Vec::new(),
            permissions: Vec::new(),
            config: BTreeMap::new(),
            records: BTreeMap::new(),
            schedules: Vec::new(),
            pieces: Vec::new(),
            actions: Vec::new(),
            filters: Vec::new(),
            filter_handlers: Vec::new(),
            slots: Vec::new(),
            content_types: Vec::new(),
            account_pages: Vec::new(),
            connections: Vec::new(),
            panels: Vec::new(),
            cards: Vec::new(),
            list_columns: Vec::new(),
            list_actions: Vec::new(),
            measures: Vec::new(),
            redirect_rules: Vec::new(),
            main_page: None,
            guest_scope: None,
            guest_moved: None,
            optional_dependencies: BTreeMap::new(),
            dependencies: BTreeMap::new(),
            security_critical: false,
            kind: PackageKind::Plugin,
            theme: None,
            catalogues: BTreeMap::new(),
        }
    }

    /// Parse and validate `plugin.toml` bytes.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_MANIFEST_BYTES {
            return Err(Error::invalid(
                "manifest",
                msg!("plugin-manifest-too-large", max = MAX_MANIFEST_BYTES),
            ));
        }
        let text = std::str::from_utf8(bytes)
            .map_err(|_| Error::invalid("manifest", msg!("plugin-manifest-not-utf8")))?;
        let manifest: Self = toml::from_str(text)
            .map_err(|error| Error::invalid("manifest", error.message().to_owned()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// The page of the administration that stands for the whole package, if it has one.
    pub fn main_page(&self) -> Option<&Route> {
        let path = self.main_page.as_deref().unwrap_or_default();
        self.routes
            .iter()
            .find(|route| route.is_page() && route.path == path)
    }

    /// Where the host mounts the plugin's routes: `/plugins/<id>/`.
    pub fn mount(&self) -> String {
        mount_for(&self.id)
    }

    /// Hook-bus and permission-registry provider name: `plugin:<id>`.
    pub fn provider(&self) -> String {
        provider_for(&self.id)
    }

    /// Prefix every declared permission id must carry: `plugin.<id>.`.
    pub fn permission_prefix(&self) -> String {
        format!("plugin.{}.", self.id)
    }

    /// The requested capabilities as a set.
    pub fn requested(&self) -> BTreeSet<Capability> {
        self.capabilities.iter().cloned().collect()
    }

    /// The id of the message translating one of this package's texts:
    /// `pkg-<id>-<what>-<key>`, the key's dots and underscores written as hyphens
    /// (`pkg-acme-permission-acme-edit-own` for the title of `acme.edit_own`).
    pub fn message_id(&self, what: &str, key: &str) -> String {
        format!(
            "{}{what}-{}",
            corlith_i18n::package_prefix(self.id.as_str()),
            key.replace(['.', '_'], "-")
        )
    }

    /// Declared permissions in registry form: their titles and descriptions translated by the
    /// package's catalogues where they have `pkg-<id>-permission-<permission>` and
    /// `pkg-<id>-permission-<permission>-description`, as declared otherwise.
    pub fn declared_permissions(&self) -> Vec<Permission> {
        let provider = self.provider();
        self.permissions
            .iter()
            .map(|spec| {
                let title = self.message_id("permission", &spec.id);
                let description = format!("{title}-description");
                let mut permission = Permission::new(
                    &provider,
                    &spec.id,
                    corlith_core::Text::translatable(
                        corlith_core::Message::new(title),
                        &spec.title,
                    ),
                )
                .description(corlith_core::Text::translatable(
                    corlith_core::Message::new(description),
                    &spec.description,
                ));
                permission.restricted = spec.restricted;
                permission
            })
            .collect()
    }

    /// Route permissions that are not declared by this plugin (i.e. core ones), which must
    /// exist in the permission registry before the plugin can be enabled.
    pub fn external_route_permissions(&self) -> BTreeSet<&str> {
        let own: BTreeSet<&str> = self.permissions.iter().map(|p| p.id.as_str()).collect();
        self.routes
            .iter()
            .map(|route| route.permission.as_str())
            .filter(|permission| !permission.is_empty() && !own.contains(permission))
            .collect()
    }

    /// The route answering `method` on relative `path`, if any.
    pub fn route(&self, method: Method, path: &str) -> Option<&Route> {
        self.routes.iter().find(|route| route.matches(method, path))
    }

    /// The interface version the component was built against (`api_version`).
    pub fn interface(&self) -> Result<InterfaceVersion> {
        InterfaceVersion::parse(&self.api_version)
            .map_err(|message| Error::invalid("api_version", message))
    }

    /// Notices for the package author and the administrator: currently only the use of a
    /// deprecated interface version.
    pub fn deprecations(&self) -> Vec<String> {
        self.interface()
            .ok()
            .and_then(InterfaceVersion::deprecation)
            .into_iter()
            .collect()
    }

    fn validate(&self) -> Result<()> {
        let mut errors = ValidationErrors::new();
        if self.id.as_str().len() > MAX_ID_LEN {
            errors.add("id", msg!("plugin-id-too-long", max = MAX_ID_LEN));
        }
        text(&mut errors, "name", &self.name, MAX_SHORT_TEXT, true);
        text(
            &mut errors,
            "description",
            &self.description,
            MAX_LONG_TEXT,
            false,
        );
        text(&mut errors, "author", &self.author, MAX_SHORT_TEXT, false);
        text(&mut errors, "license", &self.license, MAX_SHORT_TEXT, false);
        if let Err(message) = InterfaceVersion::parse(&self.api_version) {
            errors.add("api_version", message);
        }
        self.validate_dependencies(&mut errors);
        self.validate_catalogues(&mut errors);
        self.validate_capabilities(&mut errors);
        self.validate_hooks(&mut errors);
        self.validate_permissions(&mut errors);
        self.validate_routes(&mut errors);
        self.validate_config(&mut errors);
        self.validate_since(&mut errors);
        self.validate_records(&mut errors);
        self.validate_schedules(&mut errors);
        self.validate_pieces(&mut errors);
        self.validate_public_routes(&mut errors);
        self.validate_grantable_roles(&mut errors);
        self.validate_packages(&mut errors);
        self.validate_content(&mut errors);
        self.validate_public(&mut errors);
        self.validate_admin(&mut errors);
        self.validate_outside(&mut errors);
        self.validate_kind(&mut errors);
        errors.into_result()
    }

    /// Whether this is a theme package.
    pub fn is_theme(&self) -> bool {
        self.kind == PackageKind::Theme
    }

    /// A theme is data: it declares `[theme]` and nothing that runs, reaches data or
    /// changes authority. A plugin declares no `[theme]`.
    fn validate_kind(&self, errors: &mut ValidationErrors) {
        match self.kind {
            PackageKind::Plugin => {
                if self.theme.is_some() {
                    errors.add("theme", msg!("plugin-theme-only"));
                }
            }
            PackageKind::Theme => {
                let Some(theme) = &self.theme else {
                    errors.add("theme", msg!("plugin-theme-needs-spec"));
                    return;
                };
                for (field, declared) in [
                    ("capabilities", !self.capabilities.is_empty()),
                    ("hooks", !self.hooks.is_empty()),
                    ("routes", !self.routes.is_empty()),
                    ("permissions", !self.permissions.is_empty()),
                    ("config", !self.config.is_empty()),
                    ("records", !self.records.is_empty()),
                    ("schedules", !self.schedules.is_empty()),
                    ("pieces", !self.pieces.is_empty()),
                    ("dependencies", !self.dependencies.is_empty()),
                    ("security_critical", self.security_critical),
                ]
                .into_iter()
                .chain(self.extension_sections())
                {
                    if declared {
                        errors.add(field, msg!("plugin-theme-no-code"));
                    }
                }
                theme.validate(errors);
            }
        }
    }

    fn validate_catalogues(&self, errors: &mut ValidationErrors) {
        if self.catalogues.len() > MAX_CATALOGUES {
            errors.add(
                "catalogues",
                msg!("plugin-catalogues-count", max = MAX_CATALOGUES),
            );
        }
        for (language, path) in &self.catalogues {
            let code_ok = !language.is_empty()
                && language.len() <= 12
                && language
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
            if !code_ok {
                errors.add(
                    format!("catalogues.{language}"),
                    msg!("plugin-catalogue-language"),
                );
            }
            let path_ok = path.ends_with(".ftl")
                && path.len() <= 256
                && !path.starts_with('/')
                && !path
                    .split('/')
                    .any(|segment| segment.is_empty() || segment == ".." || segment == ".")
                && path
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'));
            if !path_ok {
                errors.add(
                    format!("catalogues.{language}"),
                    msg!("plugin-catalogue-path"),
                );
            }
        }
    }

    fn validate_dependencies(&self, errors: &mut ValidationErrors) {
        if self.dependencies.contains_key(&self.id) {
            errors.add("dependencies", msg!("plugin-dependency-self"));
        }
        if self.dependencies.len() > MAX_DEPENDENCIES {
            errors.add(
                "dependencies",
                msg!("plugin-dependencies-count", max = MAX_DEPENDENCIES),
            );
        }
    }

    fn validate_capabilities(&self, errors: &mut ValidationErrors) {
        let mut seen = BTreeSet::new();
        for capability in &self.capabilities {
            if !seen.insert(capability) {
                errors.add(
                    "capabilities",
                    msg!(
                        "plugin-capability-twice",
                        capability = capability.to_string()
                    ),
                );
            }
        }
        if self.capabilities.len() > MAX_ENTRIES {
            errors.add(
                "capabilities",
                msg!("plugin-capabilities-count", max = MAX_ENTRIES),
            );
        }
    }

    fn validate_hooks(&self, errors: &mut ValidationErrors) {
        let mut seen = BTreeSet::new();
        for hook in &self.hooks {
            if !is_valid_permission_id(&hook.name) {
                errors.add(
                    "hooks",
                    msg!("plugin-hook-name-invalid", hook = hook.name.as_str()),
                );
            }
            if !seen.insert(hook.name.as_str()) {
                errors.add(
                    "hooks",
                    msg!("plugin-hook-twice", hook = hook.name.as_str()),
                );
            }
            if !PRIORITY_RANGE.contains(&hook.priority) {
                errors.add(
                    "hooks",
                    msg!(
                        "plugin-hook-priority",
                        hook = hook.name.as_str(),
                        min = PRIORITY_RANGE.start().to_string(),
                        max = PRIORITY_RANGE.end().to_string()
                    ),
                );
            }
        }
        if self.hooks.len() > MAX_ENTRIES {
            errors.add("hooks", msg!("plugin-hooks-count", max = MAX_ENTRIES));
        }
    }

    fn validate_permissions(&self, errors: &mut ValidationErrors) {
        let prefix = self.permission_prefix();
        let mut seen = BTreeSet::new();
        for permission in &self.permissions {
            if !permission.id.starts_with(&prefix) || !is_valid_permission_id(&permission.id) {
                errors.add(
                    "permissions",
                    msg!(
                        "plugin-permission-id",
                        id = permission.id.as_str(),
                        prefix = prefix.as_str()
                    ),
                );
            }
            if !seen.insert(permission.id.as_str()) {
                errors.add(
                    "permissions",
                    msg!("plugin-permission-twice", id = permission.id.as_str()),
                );
            }
            text(
                errors,
                "permissions",
                &permission.title,
                MAX_SHORT_TEXT,
                true,
            );
            text(
                errors,
                "permissions",
                &permission.description,
                MAX_LONG_TEXT,
                false,
            );
        }
        if self.permissions.len() > MAX_ENTRIES {
            errors.add(
                "permissions",
                msg!("plugin-permissions-count", max = MAX_ENTRIES),
            );
        }
    }

    fn validate_routes(&self, errors: &mut ValidationErrors) {
        let own: BTreeSet<&str> = self.permissions.iter().map(|p| p.id.as_str()).collect();
        let mut seen = BTreeSet::new();
        for route in &self.routes {
            if let Err(why) = check_route_path(&route.path) {
                errors.add(
                    "routes",
                    msg!("plugin-route-path", path = route.path.as_str(), why = why),
                );
            }
            if !seen.insert((route.method, route.path.as_str())) {
                errors.add(
                    "routes",
                    msg!(
                        "plugin-route-twice",
                        method = route.method.to_string(),
                        path = route.path.as_str()
                    ),
                );
            }
            if let Some(title) = &route.title {
                text(errors, "routes", title, MAX_SHORT_TEXT, true);
                if !route.is_page() {
                    errors.add(
                        "routes",
                        msg!("plugin-route-title", path = route.path.as_str()),
                    );
                }
            }
            if route.permission.is_empty() && !route.audience.is_admin() {
                // Open to everyone, as the consent screen says.
            } else if route.permission.is_empty() {
                errors.add(
                    "routes",
                    msg!(
                        "plugin-route-needs-permission",
                        method = route.method.to_string(),
                        path = route.path.as_str()
                    ),
                );
            } else if !is_valid_permission_id(&route.permission) {
                errors.add(
                    "routes",
                    msg!(
                        "plugin-route-permission-invalid",
                        id = route.permission.as_str()
                    ),
                );
            } else if route.permission.starts_with("plugin.")
                && !own.contains(route.permission.as_str())
            {
                errors.add(
                    "routes",
                    msg!(
                        "plugin-route-permission-foreign",
                        id = route.permission.as_str()
                    ),
                );
            }
        }
        if self.routes.len() > MAX_ENTRIES {
            errors.add("routes", msg!("plugin-routes-count", max = MAX_ENTRIES));
        }
    }

    fn validate_config(&self, errors: &mut ValidationErrors) {
        validate_fields(errors, "config", &self.config);
    }
}

/// `/plugins/<id>/`.
pub fn mount_for(id: &Identifier) -> String {
    format!("/plugins/{id}/")
}

/// What the hook-bus providers of plugins start with ([`provider_for`]).
pub const PROVIDER_PREFIX: &str = "plugin:";

/// `plugin:<id>`, the provider name on the hook bus and permission registry.
pub fn provider_for(id: &Identifier) -> String {
    format!("{PROVIDER_PREFIX}{id}")
}

/// Prefix of every key/value namespace derived from a plugin id. Hosts must not give any
/// other key/value user a namespace starting with it.
pub const KV_NAMESPACE_PREFIX: &str = "plugin_";

/// The key/value namespace of plugin `id`: `plugin_<id>`.
///
/// Collision-free (a fixed prefix followed by the id, which is itself an identifier, is
/// injective) and length-safe: every id a manifest accepts (at most [`MAX_ID_LEN`]
/// characters) yields a valid identifier of at most [`Identifier::MAX_LEN`]. Longer ids
/// (which no installed plugin can have) are refused rather than truncated, since
/// truncation is what would make two plugins share a namespace.
pub fn kv_namespace(id: &Identifier) -> Result<Identifier> {
    if id.as_str().len() > MAX_ID_LEN {
        return Err(Error::invalid(
            "id",
            msg!("plugin-id-too-long-for-namespace", max = MAX_ID_LEN),
        ));
    }
    Identifier::new(format!("{KV_NAMESPACE_PREFIX}{id}"))
}

/// The configuration subtree of plugin `id`: `plugin.<id>` (keys are `plugin.<id>.<key>`).
pub fn config_prefix(id: &Identifier) -> String {
    format!("plugin.{id}")
}

pub(crate) fn text(
    errors: &mut ValidationErrors,
    field: &str,
    value: &str,
    max: usize,
    required: bool,
) {
    if required && value.trim().is_empty() {
        errors.add(field, msg!("plugin-text-empty"));
    }
    if value.len() > max {
        errors.add(field, msg!("plugin-text-too-long", max = max));
    }
    // Control characters (newlines, bidi overrides) could spoof the consent screen.
    if value.chars().any(|c| {
        c.is_control()
            || ('\u{202a}'..='\u{202e}').contains(&c)
            || ('\u{2066}'..='\u{2069}').contains(&c)
    }) {
        errors.add(field, msg!("plugin-text-control"));
    }
}

/// Route paths are relative: `""`, or `/`-separated segments of `[a-z0-9_-]` or a
/// `{param}` placeholder. Nothing that could resolve outside the mount is representable.
pub fn check_route_path(path: &str) -> std::result::Result<(), &'static str> {
    if path.is_empty() {
        return Ok(());
    }
    if path.len() > MAX_ROUTE_LEN {
        return Err("route path is too long");
    }
    if path.starts_with('/') || path.ends_with('/') {
        return Err("route paths are relative and have no leading or trailing slash");
    }
    let segments: Vec<&str> = path.split('/').collect();
    if segments.len() > MAX_ROUTE_SEGMENTS {
        return Err("route path has too many segments");
    }
    for segment in segments {
        let ok = if let Some(name) = segment.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            Identifier::new(name).is_ok()
        } else {
            !segment.is_empty()
                && segment
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        };
        if !ok {
            return Err("route segments are [a-z0-9_-] or a {param} placeholder");
        }
    }
    Ok(())
}

/// A concrete value for a `{param}` segment.
fn is_param_value(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value.len() <= 128
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = r#"
        id = "hello"
        name = "Hello"
        version = "1.2.3"
        description = "Says hello."
        author = "Someone"
        license = "MIT"
        api_version = "0.1"
        capabilities = ["log", "kv", "entity:read:article", "http:fetch:api.example.com"]

        [[hooks]]
        name = "page.props"
        priority = 10

        [[hooks]]
        name = "entity.before_save"

        [[routes]]
        method = "GET"
        path = ""
        permission = "plugin.hello.view"

        [[routes]]
        method = "POST"
        path = "items/{id}/edit"
        permission = "access content"

        [[permissions]]
        id = "plugin.hello.view"
        title = "View hello"
        restricted = true

        [config.greeting]
        type = "string"
        title = "Greeting"
        default = "Hi"
    "#;

    fn parse(toml: &str) -> Result<Manifest> {
        Manifest::parse(toml.as_bytes())
    }

    fn with(replace: &str, by: &str) -> String {
        assert!(VALID.contains(replace), "fixture lacks {replace:?}");
        VALID.replacen(replace, by, 1)
    }

    fn assert_invalid(toml: &str, needle: &str) {
        match parse(toml) {
            Err(Error::Validation(errors)) => {
                let text = errors.to_string();
                assert!(text.contains(needle), "{text:?} lacks {needle:?}");
            }
            other => panic!("expected validation error containing {needle:?}, got {other:?}"),
        }
    }

    #[test]
    fn parses_a_complete_manifest() {
        // "access content" contains a space so it is not a valid id; use a valid core one.
        let manifest = parse(&with("access content", "content.view")).expect("valid");
        assert_eq!(manifest.id.as_str(), "hello");
        assert_eq!(manifest.version, semver::Version::new(1, 2, 3));
        assert_eq!(manifest.capabilities.len(), 4);
        assert_eq!(manifest.hooks[1].priority, 0);
        assert_eq!(manifest.mount(), "/plugins/hello/");
        assert_eq!(manifest.provider(), "plugin:hello");
        assert_eq!(
            manifest
                .external_route_permissions()
                .into_iter()
                .collect::<Vec<_>>(),
            ["content.view"]
        );
        let permissions = manifest.declared_permissions();
        assert_eq!(permissions[0].provider, "plugin:hello");
        assert!(permissions[0].restricted);
        assert!(manifest.route(Method::Get, "").is_some());
        assert!(manifest.route(Method::Post, "items/42/edit").is_some());
        assert!(manifest.route(Method::Get, "items/42/edit").is_none());
        assert!(manifest.route(Method::Post, "items/../edit").is_none());
        assert!(manifest.route(Method::Post, "items/42").is_none());
        assert!(manifest.route(Method::Get, "other").is_none());
    }

    #[test]
    fn minimal_manifest_defaults_everything_else() {
        let manifest =
            parse("id = \"x\"\nname = \"X\"\nversion = \"0.1.0\"\napi_version = \"0.1\"")
                .expect("valid");
        assert!(manifest.capabilities.is_empty());
        assert!(manifest.routes.is_empty());
        assert!(manifest.config.is_empty());
    }

    #[test]
    fn ids_leave_room_for_the_host_namespace() {
        let with_id = |id: &str| {
            format!("id = \"{id}\"\nname = \"X\"\nversion = \"0.1.0\"\napi_version = \"0.2\"")
        };
        let longest = "a".repeat(MAX_ID_LEN);
        assert!(parse(&with_id(&longest)).is_ok());
        assert!(Identifier::new(format!("plugin_{longest}")).is_ok());
        assert_invalid(&with_id(&format!("{longest}a")), "at most 57");
    }

    #[test]
    fn rejects_unknown_fields_and_malformed_values() {
        let valid = with("access content", "content.view");
        for (toml, needle) in [
            (format!("{valid}\nsneaky = true"), "unknown field"),
            (
                valid.replace("restricted = true", "restricted = true\nowner = \"x\""),
                "unknown field",
            ),
            (valid.replace("\"1.2.3\"", "\"1.2\""), "manifest"),
            (
                valid.replace("id = \"hello\"", "id = \"Hello\""),
                "manifest",
            ),
            (valid.replace("\"kv\"", "\"filesystem\""), "capability"),
            (
                valid.replace("method = \"GET\"", "method = \"TRACE\""),
                "manifest",
            ),
        ] {
            assert_invalid(&toml, needle);
        }
        assert!(Manifest::parse(&vec![b'#'; MAX_MANIFEST_BYTES + 1]).is_err());
        assert!(Manifest::parse(&[0xff, 0xfe]).is_err());
    }

    #[test]
    fn rejects_unknown_api_version() {
        let valid = with("access content", "content.view");
        assert_invalid(&valid.replace("\"0.1\"", "\"9.0\""), "api_version");
    }

    #[test]
    fn permission_ids_must_carry_the_plugin_prefix() {
        let valid = with("access content", "content.view");
        for bad in [
            "plugin.other.view",
            "content.view2",
            "plugin.hello",
            "plugin.hellox.view",
        ] {
            assert_invalid(
                &valid.replace("id = \"plugin.hello.view\"", &format!("id = \"{bad}\"")),
                "permissions",
            );
        }
    }

    #[test]
    fn route_paths_cannot_escape_the_mount() {
        for bad in [
            "/admin",
            "../admin",
            "items/../../admin",
            "a//b",
            "a/",
            "./a",
            "a\\\\b",
            "%2e%2e",
            "a?b",
            "A",
            "{Bad}",
            "{}",
            "a/b/c/d/e/f/g/h/i",
        ] {
            assert!(check_route_path(bad).is_err(), "{bad:?} should be rejected");
            let toml = with("path = \"items/{id}/edit\"", &format!("path = \"{bad}\""))
                .replace("access content", "content.view");
            assert_invalid(&toml, "routes");
        }
        for good in ["", "a", "items/{id}", "a-b/c_d/9"] {
            assert!(check_route_path(good).is_ok(), "{good:?}");
        }
    }

    #[test]
    fn every_route_needs_a_valid_permission() {
        assert_invalid(VALID, "not a valid permission id"); // "access content"
        assert_invalid(&with("access content", ""), "must name a permission");
        assert_invalid(
            &with("access content", "plugin.other.admin"),
            "does not declare",
        );
        let missing = with("access content", "content.view").replace(
            "[[routes]]\n        method = \"GET\"\n        path = \"\"\n        permission = \"plugin.hello.view\"\n",
            "[[routes]]\n        method = \"GET\"\n        path = \"\"\n",
        );
        assert_invalid(&missing, "manifest");
    }

    #[test]
    fn rejects_duplicates_and_spoofing_text() {
        let valid = with("access content", "content.view");
        assert_invalid(&valid.replace("\"log\", \"kv\"", "\"kv\", \"kv\""), "twice");
        assert_invalid(
            &valid.replace("name = \"entity.before_save\"", "name = \"page.props\""),
            "twice",
        );
        assert_invalid(
            &valid.replace("name = \"Hello\"", "name = \"Hello\\u202eolleH\""),
            "control",
        );
        assert_invalid(&valid.replace("name = \"Hello\"", "name = \"  \""), "empty");
        assert_invalid(
            &valid.replace("priority = 10", "priority = -5000"),
            "priority",
        );
        assert_invalid(&valid.replace("default = \"Hi\"", "default = 3"), "default");
        assert_invalid(
            &valid.replace("name = \"page.props\"", "name = \"Page Props\""),
            "hook name",
        );
    }

    #[test]
    fn dependencies_are_parsed_and_validated() {
        let valid = with("access content", "content.view");
        let manifest = parse(&valid.replace(
            "api_version = \"0.1\"",
            "api_version = \"0.2\"\ndependencies = { base = \"^1.2\", util = \">=0.3, <0.5\" }",
        ))
        .expect("valid");
        assert_eq!(manifest.dependencies.len(), 2);
        let base = &manifest.dependencies[&Identifier::new("base").expect("id")];
        assert!(base.matches(&semver::Version::new(1, 9, 0)));
        assert!(!base.matches(&semver::Version::new(2, 0, 0)));
        assert_invalid(
            &valid.replace(
                "api_version = \"0.1\"",
                "api_version = \"0.1\"\ndependencies = { hello = \"*\" }",
            ),
            "cannot depend on itself",
        );
        assert_invalid(
            &valid.replace(
                "api_version = \"0.1\"",
                "api_version = \"0.1\"\ndependencies = { base = \"not a range\" }",
            ),
            "manifest",
        );
        assert_invalid(
            &valid.replace(
                "api_version = \"0.1\"",
                "api_version = \"0.1\"\ndependencies = { Base = \"*\" }",
            ),
            "manifest",
        );
        let many = (0..=MAX_DEPENDENCIES)
            .map(|n| format!("d{n} = \"*\""))
            .collect::<Vec<_>>()
            .join(", ");
        assert_invalid(
            &valid.replace(
                "api_version = \"0.1\"",
                &format!("api_version = \"0.1\"\ndependencies = {{ {many} }}"),
            ),
            "at most",
        );
    }

    #[test]
    fn interface_versions_and_deprecations() {
        let valid = with("access content", "content.view");
        let old = parse(&valid).expect("0.1 is still supported");
        assert_eq!(old.interface().expect("known"), InterfaceVersion::V0_1);
        assert_eq!(old.deprecations().len(), 1);
        let previous = parse(&valid.replace("\"0.1\"", "\"0.2\"")).expect("valid");
        assert_eq!(previous.interface().expect("known"), InterfaceVersion::V0_2);
        assert_eq!(previous.deprecations().len(), 1);
        let current = parse(&valid.replace("\"0.1\"", "\"0.3\"")).expect("valid");
        assert_eq!(current.interface().expect("known"), InterfaceVersion::V0_3);
        assert!(current.deprecations().is_empty());
        assert_invalid(&valid.replace("\"0.1\"", "\"0.4\""), "newer than this host");
        // A manifest built by hand (not parsed) with a bad version reports it.
        let mut manual = current;
        manual.api_version = "7".into();
        assert!(manual.interface().is_err());
        assert!(manual.deprecations().is_empty());
    }

    #[test]
    fn route_params_follow_the_pattern() {
        let route = Route::admin(Method::Get, "items/{id}/notes/{note}", "content.view");
        assert!(route.matches(Method::Get, "items/7/notes/a-b"));
        assert_eq!(
            route.params("items/7/notes/a-b"),
            [
                ("id".to_owned(), "7".to_owned()),
                ("note".to_owned(), "a-b".to_owned())
            ]
        );
        let root = Route {
            path: String::new(),
            ..route.clone()
        };
        assert!(root.params("").is_empty());
        let fixed = Route {
            path: "about".into(),
            ..route
        };
        assert!(fixed.params("about").is_empty());
    }

    /// The menu leads to the route `""`, or to another page that the package names.
    #[test]
    fn one_page_stands_for_the_package() {
        let manifest = |lines: &str| {
            Manifest::parse(
                format!(
                    "id = \"hello\"\nname = \"Hello\"\nversion = \"1.0.0\"\n\
                     api_version = \"0.3\"\n{lines}\n\
                     [[permissions]]\nid = \"plugin.hello.view\"\ntitle = \"View\"\n\
                     [[routes]]\nmethod = \"GET\"\npath = \"list\"\npermission = \"plugin.hello.view\"\n\
                     [[routes]]\nmethod = \"GET\"\npath = \"one/{{id}}\"\npermission = \"plugin.hello.view\"\n\
                     [[routes]]\nmethod = \"POST\"\npath = \"\"\npermission = \"plugin.hello.view\"\n\
                     [[routes]]\nmethod = \"GET\"\npath = \"open\"\naudience = \"public\"\n"
                )
                .as_bytes(),
            )
        };
        let without = manifest("").expect("reads");
        assert!(without.main_page().is_none(), "a form's target is no page");
        let named = manifest("main_page = \"list\"").expect("reads");
        assert_eq!(
            named.main_page().map(|route| route.path.as_str()),
            Some("list")
        );
        for wrong in ["", "nowhere", "one/{id}", "open"] {
            assert!(
                manifest(&format!("main_page = \"{wrong}\"")).is_err(),
                "{wrong}"
            );
        }
    }

    /// Only what can be linked has a name, and the name cannot spoof the page it stands on.
    #[test]
    fn a_page_of_the_administration_may_have_a_name() {
        let route =
            |lines: &str| {
                Manifest::parse(format!(
                "id = \"hello\"\nname = \"Hello\"\nversion = \"1.0.0\"\napi_version = \"0.3\"\n\
                 [[permissions]]\nid = \"plugin.hello.view\"\ntitle = \"View\"\n\
                 [[routes]]\npermission = \"plugin.hello.view\"\n{lines}\n"
            ).as_bytes())
            };
        let named =
            route("method = \"GET\"\npath = \"new\"\ntitle = \"New form\"").expect("a name");
        assert_eq!(named.routes[0].title.as_deref(), Some("New form"));
        assert!(named.routes[0].is_new());
        for wrong in [
            "method = \"POST\"\npath = \"new\"\ntitle = \"New form\"",
            "method = \"GET\"\npath = \"forms/{form}\"\ntitle = \"One form\"",
            "method = \"GET\"\npath = \"new\"\ntitle = \" \"",
            "method = \"GET\"\npath = \"new\"\ntitle = \"a\\u202eb\"",
        ] {
            assert!(route(wrong).is_err(), "{wrong}");
        }
        // Another name asks for nothing: an update with it needs no new review.
        let renamed =
            route("method = \"GET\"\npath = \"new\"\ntitle = \"Another\"").expect("a name");
        assert!(named.routes[0].serves_as(&renamed.routes[0]));
        let elsewhere =
            route("method = \"GET\"\npath = \"old\"\ntitle = \"New form\"").expect("a name");
        assert!(!named.routes[0].serves_as(&elsewhere.routes[0]));
    }
}
