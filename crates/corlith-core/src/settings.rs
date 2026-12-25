//! Layered configuration: built-in defaults, then an optional TOML file, then environment
//! variables (`CORLITH_SECTION__KEY`, double underscore between levels).

use std::path::{Path, PathBuf};

use figment::Figment;
use figment::providers::{Env, Format, Serialized, Toml};
use serde::{Deserialize, Serialize};

use crate::official::OfficialKeys;
use crate::{Error, Result, brand};

/// Deployment environment. Production turns the safety checks in [`Settings::validate`]
/// from warnings into hard failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
    #[default]
    Development,
    Test,
    Production,
}

impl Environment {
    pub fn is_production(self) -> bool {
        self == Self::Production
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    /// Site name shown in the UI.
    pub name: String,
    /// Public base URL, no trailing slash.
    pub base_url: String,
    pub environment: Environment,
    /// Not used, and not a security control: nothing in Corlith is signed with a
    /// site-wide key. Sessions, CSRF tokens and account tokens are random values the server
    /// stores (hashed where they are credentials), so there is nothing a key would add.
    /// Accepted only so existing configuration keeps loading; a non-empty value is
    /// reported at startup ([`Settings::ignored`]).
    pub secret_key: String,
    /// **Unsafe.** Let production run with a plain-`http` `base_url`. Links in account mail
    /// (password reset, sign-up confirmation) are built from `base_url` and carry one-time
    /// tokens; over plain http anyone on the path can read and redeem them first, so
    /// production refuses it unless this says the risk is accepted. Default false;
    /// development and test are not affected.
    pub allow_insecure_base_url: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HttpSettings {
    /// Socket address to listen on.
    pub bind: String,
    /// Reverse proxies whose `X-Forwarded-For` is believed: addresses (`10.0.0.5`) or
    /// networks (`10.0.0.0/24`, `fd00:0:0:1::/64`). Empty (the default) trusts no proxy: the client
    /// address is always the socket peer and the header is ignored. With proxies listed,
    /// a request from one of them is attributed to the right-most `X-Forwarded-For` hop
    /// that is not itself a trusted proxy.
    ///
    /// An entry must be narrow (every environment refuses the others): a range inside one
    /// internal block (loopback, RFC 1918, link-local, unique-local `fc00::/7`) of at most a /16
    /// (IPv4) or /56 (IPv6) unless [`trust_wide_internal_proxy_ranges`](Self::trust_wide_internal_proxy_ranges)
    /// says otherwise, or a public range of at most a /24 (IPv4) or /48 (IPv6). Wider public ranges (a provider's
    /// published proxy ranges) need [`trust_public_proxy_ranges`](Self::trust_public_proxy_ranges)
    /// and are never wider than a /8 (IPv4) or /16 (IPv6): trusting the whole address space
    /// would let every client choose its own address with the header.
    pub trusted_proxies: Vec<String>,
    /// Accept public `trusted_proxies` ranges wider than a /24 (IPv4) or /48 (IPv6), up to a
    /// /8 or /16: a provider's published proxy ranges. Anyone who can send requests from
    /// inside such a range can choose the client address the site sees. Default false.
    pub trust_public_proxy_ranges: bool,
    /// Accept internal `trusted_proxies` ranges wider than a /16 (IPv4) or /56 (IPv6), such as
    /// `10.0.0.0/8` or `fc00::/7`. Every host inside a trusted range is trusted as a proxy, so
    /// each can choose the client address the site sees (eighth review Y3): on a shared cluster
    /// network that is every other tenant and pod. Default false: name your proxies' own
    /// addresses or their narrow network instead.
    pub trust_wide_internal_proxy_ranges: bool,
    /// Whether the application sits behind a reverse proxy. Production refuses to start
    /// until this is decided, on every bind address (a container listening on `0.0.0.0`
    /// behind a proxy cannot be told apart from one clients reach directly, and a proxy that
    /// adds no forwarding header cannot be detected at all): name the proxy in
    /// `trusted_proxies`, or set this to `false` to say clients connect directly (a private
    /// network, a load balancer that preserves addresses). Otherwise every visitor could share
    /// the proxy's address, so one visitor could use up every rate limit and mail budget keyed
    /// by client. Unset by default; `true` does not replace naming the proxy.
    pub behind_proxy: Option<bool>,
}

/// The internal blocks a trusted proxy range may lie within without
/// [`HttpSettings::trust_public_proxy_ranges`] (see [`is_internal_address`]).
const INTERNAL_BLOCKS: &[&str] = &[
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "127.0.0.0/8",
    "169.254.0.0/16",
    "::1/128",
    "fc00::/7",
    "fe80::/10",
];

/// Loopback, private (RFC 1918), unique-local or link-local: not a public address.
pub fn is_internal_address(ip: std::net::IpAddr) -> bool {
    match ip.to_canonical() {
        std::net::IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        std::net::IpAddr::V6(ip) => {
            let first = ip.segments()[0];
            ip.is_loopback() || first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80
        }
    }
}

/// An IP network (`addr/prefix`), or one address (full prefix).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpNetwork {
    addr: std::net::IpAddr,
    prefix: u8,
}

impl IpNetwork {
    /// `10.0.0.5`, `10.0.0.0/8`, `::1`, `fd00::/8`. IPv4-mapped IPv6 is read as IPv4.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        let (addr, prefix) = match text.split_once('/') {
            Some((addr, prefix)) => (addr, Some(prefix)),
            None => (text, None),
        };
        let invalid = || Error::config(format!("`{text}` is not an IP address or network"));
        let addr = addr
            .parse::<std::net::IpAddr>()
            .map_err(|_| invalid())?
            .to_canonical();
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            Some(prefix) => prefix.parse::<u8>().map_err(|_| invalid())?,
            None => max,
        };
        if prefix > max {
            return Err(invalid());
        }
        Ok(Self { addr, prefix })
    }

    /// Whether `ip` is inside this network.
    pub fn contains(&self, ip: std::net::IpAddr) -> bool {
        fn masked(bits: u128, width: u32, prefix: u8) -> u128 {
            if prefix == 0 {
                0
            } else {
                bits >> (width - u32::from(prefix))
            }
        }
        match (self.addr, ip.to_canonical()) {
            (std::net::IpAddr::V4(net), std::net::IpAddr::V4(ip)) => {
                masked(u32::from(net).into(), 32, self.prefix)
                    == masked(u32::from(ip).into(), 32, self.prefix)
            }
            (std::net::IpAddr::V6(net), std::net::IpAddr::V6(ip)) => {
                masked(u128::from(net), 128, self.prefix)
                    == masked(u128::from(ip), 128, self.prefix)
            }
            _ => false,
        }
    }

    /// Whether every address of `self` lies inside `outer`.
    pub fn within(&self, outer: &Self) -> bool {
        self.addr.is_ipv4() == outer.addr.is_ipv4()
            && self.prefix >= outer.prefix
            && outer.contains(self.addr)
    }

    /// The prefix length (32 or 128 for one address).
    pub fn prefix(&self) -> u8 {
        self.prefix
    }

    /// Whether the whole range lies inside one internal block (loopback, RFC 1918,
    /// link-local, unique-local).
    pub fn is_internal(&self) -> bool {
        INTERNAL_BLOCKS
            .iter()
            .filter_map(|block| Self::parse(block).ok())
            .any(|block| self.within(&block))
    }

    /// Why this range is too broad to trust as a proxy (see
    /// [`HttpSettings::trusted_proxies`]), if it is.
    fn too_broad(&self, trust_public_ranges: bool, trust_wide_internal: bool) -> Option<String> {
        if self.is_internal() {
            // Eighth review Y3: every host inside a trusted range can choose its client
            // address, so a wide internal range (another tenant's pods) needs saying so by
            // name. Loopback is one host, whatever its prefix.
            let (narrow, family) = if self.addr.is_ipv4() {
                (16, "IPv4")
            } else {
                (56, "IPv6")
            };
            let loopback = self.addr.is_loopback()
                && Self::parse(if self.addr.is_ipv4() {
                    "127.0.0.0/8"
                } else {
                    "::1/128"
                })
                .is_ok_and(|block| self.within(&block));
            if self.prefix >= narrow || loopback || trust_wide_internal {
                return None;
            }
            return Some(format!(
                "is an internal range wider than a /{narrow} ({family}): every host inside it \
                 could choose the client address the site sees; name your proxies' own \
                 addresses or narrow network, or set http.trust_wide_internal_proxy_ranges = \
                 true if every host in it is yours"
            ));
        }
        let v4 = self.addr.is_ipv4();
        let (narrow, widest) = if v4 { (24, 8) } else { (48, 16) };
        if self.prefix >= narrow {
            None
        } else if self.prefix < widest {
            Some(format!(
                "covers public addresses wholesale (wider than a /{widest}): every client could \
                 choose its own address with X-Forwarded-For; name your proxies' own addresses \
                 or networks"
            ))
        } else if trust_public_ranges {
            None
        } else {
            Some(format!(
                "is a public range wider than a /{narrow}: anyone sending from inside it could \
                 choose the client address the site sees; name your proxies' own addresses, or \
                 set http.trust_public_proxy_ranges = true for a provider's published ranges"
            ))
        }
    }
}

impl HttpSettings {
    /// Whether [`bind`](Self::bind) is a loopback, private or link-local address (or
    /// `localhost`): where an application behind a reverse proxy listens.
    pub fn binds_internally(&self) -> bool {
        let bind = self.bind.trim();
        let host = match bind.parse::<std::net::SocketAddr>() {
            Ok(address) => return is_internal_address(address.ip()),
            Err(_) => bind.rsplit_once(':').map_or(bind, |(host, _)| host),
        };
        let host = host.trim_matches(|c| c == '[' || c == ']');
        host.eq_ignore_ascii_case("localhost")
            || host
                .parse::<std::net::IpAddr>()
                .is_ok_and(is_internal_address)
    }

    /// Refuse a `trusted_proxies` entry that does not parse or is too broad (see
    /// [`trusted_proxies`](Self::trusted_proxies)).
    fn validate_proxies(&self) -> Result<()> {
        for entry in &self.trusted_proxies {
            let network = IpNetwork::parse(entry)
                .map_err(|error| Error::config(format!("http.trusted_proxies: {error}")))?;
            if let Some(why) = network.too_broad(
                self.trust_public_proxy_ranges,
                self.trust_wide_internal_proxy_ranges,
            ) {
                return Err(Error::config(format!(
                    "http.trusted_proxies: `{}` {why}",
                    entry.trim()
                )));
            }
        }
        Ok(())
    }

    /// Production must say whether a proxy is in front, on every bind (see
    /// [`behind_proxy`](Self::behind_proxy)): the proxy named in `trusted_proxies`, or
    /// `behind_proxy = false`.
    fn proxy_decision(&self) -> Result<()> {
        if !self.trusted_proxies.is_empty() {
            return Ok(());
        }
        match self.behind_proxy {
            Some(false) => Ok(()),
            Some(true) => Err(Error::config(
                "http.behind_proxy = true needs the proxy named in http.trusted_proxies (its \
                 address or network): otherwise every visitor shares the proxy's address, so one \
                 visitor could use up every per-client limit for everyone",
            )),
            None => Err(Error::config(format!(
                "http.behind_proxy must be decided in production (http.bind is {}): if a reverse \
                 proxy or load balancer is in front, name it in http.trusted_proxies; if clients \
                 connect to this address directly with their own addresses, set \
                 http.behind_proxy = false. A proxy that is not declared makes every visitor share \
                 its address, so one visitor could use up every per-client limit (sign-in \
                 throttling, mail budgets) for everyone",
                self.bind
            ))),
        }
    }

    /// [`HttpSettings::trusted_proxies`], parsed (entries that do not parse are left out;
    /// [`Settings::validate`] refuses them).
    pub fn trusted_proxy_networks(&self) -> Vec<IpNetwork> {
        self.trusted_proxies
            .iter()
            .filter_map(|entry| IpNetwork::parse(entry).ok())
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabaseSettings {
    /// `sqlite://<file>`, `postgres://…`, `mysql://…` or `mariadb://…`; the scheme selects
    /// the backend. The default is a SQLite file under `storage/`.
    pub url: String,
    pub max_connections: u32,
    /// How long opening a connection may take before it fails, in seconds (also when the
    /// pool opens one later).
    pub connect_timeout_secs: u64,
    /// The schema owner's connection (Postgres, MySQL/MariaDB): when set, migrations run
    /// on it and `url` is the low-privilege runtime role (`corlith db harden`), which then
    /// has no DDL and cannot change or delete audit records or ledger entries. SQLite has
    /// no roles; there it must stay unset.
    pub owner_url: Option<String>,
    /// The runtime role `url` signs in as. With `owner_url`, its table privileges are
    /// granted again after every migration run (new tables included).
    pub runtime_role: Option<String>,
}

impl DatabaseSettings {
    /// Refuse an `owner_url` on SQLite (it has no roles) or beside a different backend,
    /// and a `runtime_role` that is not a plain identifier (it is written into `GRANT`
    /// statements).
    pub fn validate_roles(&self) -> Result<()> {
        let scheme = |url: &str| {
            url.split_once(':')
                .map(|(scheme, _)| scheme.to_ascii_lowercase())
        };
        let backend = |scheme: Option<String>| match scheme.as_deref() {
            Some("postgres" | "postgresql") => "postgres",
            Some("mysql" | "mariadb") => "mysql",
            _ => "sqlite",
        };
        if let Some(owner) = self.owner_url.as_deref() {
            if backend(scheme(&self.url)) == "sqlite" {
                return Err(Error::config(
                    "database.owner_url: SQLite has no database roles; leave it unset",
                ));
            }
            if backend(scheme(owner)) != backend(scheme(&self.url)) {
                return Err(Error::config(
                    "database.owner_url must name the same database server type as database.url",
                ));
            }
        }
        if let Some(role) = self.runtime_role.as_deref()
            && !valid_role_name(role)
        {
            return Err(Error::config(format!(
                "database.runtime_role: `{role}` must be 1 to 32 lowercase letters, digits or \
                 underscores, starting with a letter"
            )));
        }
        Ok(())
    }

    /// Whether `url` names an in-memory SQLite database, in any spelling the driver
    /// accepts: `sqlite::memory:`, an empty path (`sqlite:`, `sqlite://`), `mode=memory`
    /// or `vfs=memdb` in the query string. Its data disappears with the process, so
    /// production refuses it.
    pub fn is_memory_sqlite(&self) -> bool {
        let url = self.url.trim().to_ascii_lowercase();
        let Some(rest) = url.strip_prefix("sqlite:") else {
            return false;
        };
        let rest = rest.strip_prefix("//").unwrap_or(rest);
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        path.is_empty()
            || path.starts_with(":memory:")
            || query.split('&').any(|pair| {
                let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                (key == "mode" && value == "memory") || (key == "vfs" && value.starts_with("mem"))
            })
    }
}

/// Whether `name` is a role name Corlith writes into `GRANT` statements: 1 to 32
/// lowercase ASCII letters, digits or underscores, starting with a letter.
pub fn valid_role_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// A secret kept in the settings file: never shown (`Debug` and `Serialize` print a
/// placeholder), read only through [`SecretText::expose`].
#[derive(Clone, PartialEq, Eq)]
pub struct SecretText(String);

impl From<&str> for SecretText {
    fn from(text: &str) -> Self {
        Self::new(text)
    }
}

impl From<String> for SecretText {
    fn from(text: String) -> Self {
        Self(text)
    }
}

impl<'de> Deserialize<'de> for SecretText {
    /// From text alone. What is written like a number or a truth value (as a key in the environment
    /// may be) is refused without repeating it, which the usual message would do.
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        struct Text;

        fn refused<E: serde::de::Error>() -> std::result::Result<SecretText, E> {
            Err(E::custom(
                "a secret must be text: put it in quotation marks (in the environment, inside the \
                 value: '\"...\"')",
            ))
        }

        impl serde::de::Visitor<'_> for Text {
            type Value = SecretText;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a secret as text")
            }

            fn visit_str<E>(self, text: &str) -> std::result::Result<SecretText, E> {
                Ok(SecretText::new(text))
            }

            fn visit_bool<E: serde::de::Error>(
                self,
                _: bool,
            ) -> std::result::Result<SecretText, E> {
                refused()
            }

            fn visit_i64<E: serde::de::Error>(self, _: i64) -> std::result::Result<SecretText, E> {
                refused()
            }

            fn visit_i128<E: serde::de::Error>(
                self,
                _: i128,
            ) -> std::result::Result<SecretText, E> {
                refused()
            }

            fn visit_u64<E: serde::de::Error>(self, _: u64) -> std::result::Result<SecretText, E> {
                refused()
            }

            fn visit_u128<E: serde::de::Error>(
                self,
                _: u128,
            ) -> std::result::Result<SecretText, E> {
                refused()
            }

            fn visit_f64<E: serde::de::Error>(self, _: f64) -> std::result::Result<SecretText, E> {
                refused()
            }
        }

        deserializer.deserialize_str(Text)
    }
}

impl SecretText {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The secret itself: pass it to what needs it, never log it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SecretText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretText(..)")
    }
}

impl Serialize for SecretText {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str("[redacted]")
    }
}

/// Limits and trust policy for sandboxed plugins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginSettings {
    /// Directory holding installed plugin packages.
    pub dir: PathBuf,
    /// Accept packages without a valid signature. Never allowed in production.
    pub allow_unsigned: bool,
    /// Hex-encoded ed25519 public keys of trusted publishers.
    pub trusted_keys: Vec<String>,
    /// Revoked publisher keys (hex), outside the database: nothing they signed installs
    /// or runs, whatever the database says. A key revoked at run time is also recorded in
    /// the plugin directory (`.revoked-keys`) and should be added here; the plugin manager
    /// is given the union of both and of the publisher ledger, so emptying the ledger
    /// cannot lift a revocation.
    pub revoked_keys: Vec<String>,
    /// Computation budget for a single call into a plugin.
    pub fuel_per_call: u64,
    /// Linear-memory ceiling per plugin instance.
    pub max_memory_bytes: u64,
    /// Wall-clock ceiling for a single call into a plugin.
    pub call_timeout_ms: u64,
    /// How an upgrade that needs no review is activated: `stage_security_critical` (the
    /// default: upgrades of security-critical plugins — those supplying access, query
    /// restriction, validation or veto hooks with the authority to influence them, or
    /// declaring themselves so — are staged for an administrator's approval while the
    /// running version keeps running; every other upgrade activates at once), `auto`
    /// (every upgrade activates at once) or `stage_all` (every upgrade is staged).
    pub install_gate: InstallGateSetting,
    /// Staged rollout (`[plugins.release_age]`): how old a release must be before it
    /// replaces a running version automatically.
    /// The secret (at least 64 hex digits: 32 bytes) that authenticates the publisher ledger,
    /// kept here and not in the database: without it, whoever can write to the database can
    /// append a ledger entry the manager trusts (a pin, an exemption). Generate one with
    /// `corlith plugin ledger-key generate`. Production refuses to start while it is unset and a
    /// plugin is installed (see `allow_unauthenticated_ledger`). Never logged.
    pub ledger_key: Option<SecretText>,
    /// **Unsafe.** Let production run (and install plugins) without a `ledger_key`. Without
    /// one, production refuses to start while any plugin is installed, and refuses to install
    /// the first one: the publisher ledger would be only as trustworthy as the database. Setting
    /// this accepts that risk explicitly; every start that relies on it warns and writes an
    /// audit record (`plugin.ledger_unauthenticated`). Default false; development and test
    /// are not affected.
    pub allow_unauthenticated_ledger: bool,
    pub release_age: ReleaseAgeSettings,
    /// `[plugins.quotas]`: what each plugin may keep and send at most.
    pub quotas: PluginQuotaSettings,
    /// Trust the publisher keys that come with Corlith ([`crate::official`]) as if they stood in
    /// `trusted_keys`. Default true; false leaves only the site's own.
    pub trust_official_publisher: bool,
    /// `[plugins.catalogue]`: the plugins an administrator can browse.
    pub catalogue: CatalogueSettings,
    /// The keys that come with Corlith.
    #[serde(skip)]
    pub official: OfficialKeys,
}

impl PluginSettings {
    /// Every trusted publisher key: the site's own, then those that come with Corlith unless
    /// they are left out.
    pub fn all_trusted_keys(&self) -> Vec<String> {
        let official = self.official.publisher_keys.iter();
        let official = official.filter(|_| self.trust_official_publisher);
        self.trusted_keys.iter().chain(official).cloned().collect()
    }
}

/// `[plugins.catalogue]`: where the plugins an administrator can browse are listed. Nothing is
/// asked of the address before an administrator opens the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CatalogueSettings {
    /// False: no page to browse, and no request for one.
    pub enabled: bool,
    /// The catalogue's file (`https://…/index.json`), or the folder of this server it lies in (an
    /// absolute path), for networks without connections to others.
    pub address: String,
    /// Hex ed25519 keys that sign its lists. Empty: the keys that come with Corlith, for the
    /// official catalogue only.
    pub keys: Vec<String>,
    /// Hex ed25519 keys of its reserve, which says which keys sign from then on when they
    /// change. Empty: then only this setting changes them.
    pub reserve: Vec<String>,
    /// False: the site never looks for updates on its own, and does not ask whether it should.
    pub daily_look: bool,
}

impl Default for CatalogueSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            address: crate::official::CATALOGUE_ADDRESS.to_owned(),
            keys: Vec::new(),
            reserve: Vec::new(),
            daily_look: true,
        }
    }
}

impl CatalogueSettings {
    pub fn is_official(&self) -> bool {
        self.address == crate::official::CATALOGUE_ADDRESS
    }

    /// It is a folder of this server, not an address.
    pub fn is_folder(&self) -> bool {
        Path::new(&self.address).is_absolute()
    }

    /// The server's name, or the folder.
    pub fn place(&self) -> String {
        if self.is_folder() {
            return self.address.clone();
        }
        let after = self.address.strip_prefix("https://").unwrap_or_default();
        after.split('/').next().unwrap_or_default().to_owned()
    }

    /// Refuse an address that nothing could be fetched from, and one without a key to check it.
    pub fn validate(&self) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        let refused = |why: &str| Err(Error::config(format!("plugins.catalogue.{why}")));
        for (name, keys) in [("keys", &self.keys), ("reserve", &self.reserve)] {
            for key in keys {
                let key = key.trim();
                if key.len() != 64 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    return refused(&format!("{name}: `{key}` is not a key (64 hex digits)"));
                }
            }
        }
        if !self.is_folder() {
            let rest = self.address.strip_prefix("https://");
            let parts = rest.and_then(|rest| rest.split_once('/'));
            let plain = |text: &str| {
                text.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
            };
            let fits = parts.is_some_and(|(host, path)| {
                host.contains('.')
                    && plain(host)
                    && plain(path)
                    && !path.ends_with('/')
                    && !path.is_empty()
                    && !path
                        .split('/')
                        .any(|name| name.is_empty() || name.starts_with('.'))
            });
            if !fits {
                return refused(
                    "address must be https://<server>/<path to the file>, without a port, a name \
                     or a query, or the absolute path of a folder of this server",
                );
            }
        }
        if self.keys.is_empty() && !self.is_official() {
            return refused(
                "keys must name the key that signs this catalogue: the keys that come with \
                 Corlith are for the official one only",
            );
        }
        Ok(())
    }
}

/// `[plugins.quotas]`: limits of every plugin, each held to its own. (Its jobs are held to
/// `[jobs.quotas]`, its key/value entries to the key/value quota.)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginQuotaSettings {
    /// Records over all collections of one plugin.
    pub max_records: u64,
    /// Bytes its records take together.
    pub max_record_bytes: u64,
    /// Messages it may send in any sixty minutes.
    pub mail_per_hour: u64,
    /// Bytes of the media library's files it saved.
    pub max_media_bytes: u64,
}

impl Default for PluginQuotaSettings {
    fn default() -> Self {
        Self {
            max_records: 100_000,
            max_record_bytes: 256 * 1024 * 1024,
            mail_per_hour: 500,
            max_media_bytes: 1024 * 1024 * 1024,
        }
    }
}

/// `[plugins.release_age]`: the soak period of upgrades that would activate on their own.
/// Reviews of security-relevant changes stay mandatory whatever this says; it only delays
/// what needs no review, so a release from a stolen key or a compromised pipeline can be
/// noticed and its key revoked before it reaches this site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReleaseAgeSettings {
    /// The minimum age, in hours, measured from the publication time the publisher signed
    /// (default 24). Zero turns the soak period off.
    pub minimum_hours: u64,
    /// What a package whose signature carries no publication time gets.
    pub undated: UndatedReleaseSetting,
    /// Per-plugin minimum ages in hours (plugin id → hours; zero: no wait for that plugin).
    pub overrides: std::collections::BTreeMap<String, u64>,
    /// Hex ed25519 public keys of registries whose signed `urgent` attestations skip the
    /// wait (never the publisher's own key).
    pub registry_keys: Vec<String>,
}

/// The longest soak period a setting may name: one year.
pub const MAX_RELEASE_AGE_HOURS: u64 = 24 * 365;

impl Default for ReleaseAgeSettings {
    fn default() -> Self {
        Self {
            minimum_hours: 24,
            undated: UndatedReleaseSetting::SoakFromArrival,
            overrides: std::collections::BTreeMap::new(),
            registry_keys: Vec::new(),
        }
    }
}

/// See [`ReleaseAgeSettings::undated`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UndatedReleaseSetting {
    /// The soak period runs from when this site first saw the package (the default).
    #[default]
    SoakFromArrival,
    /// The package waits for an administrator's approval.
    Review,
    /// No wait.
    Allow,
}

impl ReleaseAgeSettings {
    /// Refuse unusable values: an age beyond a year, an override for something that is not
    /// a plugin id, a registry key that is not 64 hex digits.
    pub fn validate(&self) -> Result<()> {
        if self.minimum_hours > MAX_RELEASE_AGE_HOURS {
            return Err(Error::config(format!(
                "plugins.release_age.minimum_hours: at most {MAX_RELEASE_AGE_HOURS} (one year)"
            )));
        }
        for (id, hours) in &self.overrides {
            if crate::Identifier::new(id.as_str()).is_err() {
                return Err(Error::config(format!(
                    "plugins.release_age.overrides: `{id}` is not a plugin id"
                )));
            }
            if *hours > MAX_RELEASE_AGE_HOURS {
                return Err(Error::config(format!(
                    "plugins.release_age.overrides.{id}: at most {MAX_RELEASE_AGE_HOURS} hours"
                )));
            }
        }
        for key in &self.registry_keys {
            let key = key.trim();
            if key.len() != 64 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(Error::config(format!(
                    "plugins.release_age.registry_keys: `{key}` is not a registry key (64 hex digits)"
                )));
            }
        }
        Ok(())
    }
}

/// See [`PluginSettings::install_gate`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallGateSetting {
    Auto,
    #[default]
    StageSecurityCritical,
    StageAll,
}

/// Where the compiled frontend lives.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AssetSettings {
    /// Directory containing the Vite build output (and `.vite/manifest.json`).
    pub build_dir: PathBuf,
    /// When set, assets are served from the Vite dev server instead of the build.
    pub dev_server_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StorageSettings {
    /// Directory for uploaded files.
    pub files_dir: PathBuf,
}

/// Which model API the assistant talks to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AiProvider {
    /// The Anthropic Messages API (needs `ai.api_key`).
    #[default]
    Anthropic,
    /// Any server speaking the OpenAI chat-completions API: OpenAI itself, or a self-hosted
    /// model behind vLLM, llama.cpp, Ollama, text-generation-inference or LiteLLM. Needs
    /// `ai.base_url`; `ai.api_key` is optional.
    OpenaiCompatible,
}

/// How a model delivers structured results (the plugin draft).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AiToolCalling {
    /// The API's own tool/function calling.
    #[default]
    Native,
    /// For models served without tool calling: the model is asked to write each call as
    /// JSON in a delimited block, which is parsed and validated strictly.
    Prompted,
}

/// Settings for the model provider and what uses it.
///
/// The settings from `provider` to `data` describe one provider, **the one of `[ai]` itself**.
/// `providers` names more of them, and `site_assistant_provider` and `plugin_assistant_provider`
/// say which one each user of a model asks. Whoever asks a model goes by a [`ModelSource`]
/// ([`AiSettings::source_for`]), which holds a provider together with its own policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AiSettings {
    /// API key for the model provider. Required for `anthropic` (the assistant is disabled
    /// when absent); optional for `openai_compatible`, where many local servers need none.
    /// Never logged.
    pub api_key: Option<SecretText>,
    /// Model identifier; the provider's default is used when absent (`openai_compatible`
    /// has no default and requires it).
    pub model: Option<String>,
    /// Which API to use.
    pub provider: AiProvider,
    /// API origin, including any version path for `openai_compatible` (for example
    /// `http://127.0.0.1:11434/v1`). Required for `openai_compatible`; overrides the
    /// default origin for `anthropic`. Plain `http` is refused in production unless the
    /// host is loopback or `allow_insecure_http` is set.
    pub base_url: Option<String>,
    /// How the model delivers structured results.
    pub tool_calling: AiToolCalling,
    /// Wall-clock limit for one HTTP attempt, in seconds (provider default when absent).
    pub timeout_secs: Option<u64>,
    /// Retries after a failed attempt (provider default when absent).
    pub max_retries: Option<u32>,
    /// Permit a plain-`http` `base_url` on a non-loopback host in production.
    pub allow_insecure_http: bool,
    /// The provider is the site's own: what it is sent stays with whoever runs the site. Said by
    /// the operator, never guessed from `base_url` (what listens on this machine may pass
    /// everything on), and only of a provider whose `base_url` is given.
    pub self_hosted: bool,
    /// Which classes of the site's data the provider of `[ai]` itself may be sent.
    pub data: AiDataSettings,
    /// More providers, by name (`[ai.providers.NAME]`), each with its own policy. One is asked
    /// only where a setting names it.
    pub providers: std::collections::BTreeMap<String, AiProviderSettings>,
    /// The name of the provider the site-owner assistant asks. Unset: the one of `[ai]` itself.
    pub site_assistant_provider: Option<String>,
    /// The name of the provider the plugin assistant asks. Unset: the one of `[ai]` itself.
    pub plugin_assistant_provider: Option<String>,
    /// Offer the site-owner assistant (plain language to a plan of changes) to accounts with its
    /// permission. Off unless a provider is configured too.
    pub site_assistant: bool,
    /// The most tokens one person uses with the site-owner assistant in a day (UTC). Unset:
    /// [`SITE_ASSISTANT_DAILY_TOKENS`].
    pub site_assistant_daily_tokens: Option<u64>,
}

/// One named model provider (`[ai.providers.NAME]`). The settings it shares with `[ai]` mean what
/// they mean there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiProviderSettings {
    /// Which API it speaks.
    pub provider: AiProvider,
    /// Give it in the environment (`CORLITH_AI__PROVIDERS__NAME__API_KEY`). Never logged.
    #[serde(default)]
    pub api_key: Option<SecretText>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub tool_calling: AiToolCalling,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    #[serde(default)]
    pub max_retries: Option<u32>,
    #[serde(default)]
    pub allow_insecure_http: bool,
    /// **Its policy**: the classes of the site's data it may be sent. What is not listed is
    /// refused, and without a list nothing of the site is sent, wherever the provider runs:
    /// `ai.data` does not count here.
    #[serde(default)]
    pub data: Vec<DataClass>,
}

/// Who asks a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelUser {
    /// The site-owner assistant.
    SiteAssistant,
    /// The assistant that drafts plugins, in the admin and as `corlith ai`.
    PluginAssistant,
}

impl ModelUser {
    pub const ALL: [Self; 2] = [Self::SiteAssistant, Self::PluginAssistant];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SiteAssistant => "site_assistant",
            Self::PluginAssistant => "plugin_assistant",
        }
    }

    /// The setting that names its provider.
    pub fn setting(self) -> &'static str {
        match self {
            Self::SiteAssistant => "ai.site_assistant_provider",
            Self::PluginAssistant => "ai.plugin_assistant_provider",
        }
    }
}

/// One provider as the settings describe it, and what it may be sent: the two stay together, so
/// that no provider is asked under the policy of another.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelSource {
    name: Option<String>,
    connection: AiSettings,
    may_receive: Vec<DataClass>,
}

impl ModelSource {
    /// Its name; none for the provider of `[ai]` itself.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// How it is reached.
    pub fn connection(&self) -> &AiSettings {
        &self.connection
    }

    /// The classes of the site's data it may be sent.
    pub fn may_receive(&self) -> &[DataClass] {
        &self.may_receive
    }

    /// Where its settings are: `ai`, or `ai.providers.NAME`.
    pub fn section(&self) -> String {
        match &self.name {
            Some(name) => format!("ai.providers.{name}"),
            None => "ai".to_owned(),
        }
    }

    /// The setting that lists what it may be sent.
    pub fn data_setting(&self) -> String {
        match (&self.name, self.connection.self_hosted) {
            (Some(_), _) => format!("{}.data", self.section()),
            (None, true) => "ai.data.self_hosted".to_owned(),
            (None, false) => "ai.data.outside".to_owned(),
        }
    }

    /// The environment variable that holds its key.
    pub fn key_variable(&self) -> String {
        let section = self.section().to_ascii_uppercase().replace('.', "__");
        format!("{}{section}__API_KEY", brand::ENV_PREFIX)
    }

    fn validate(&self, production: bool) -> Result<()> {
        let at = self.section();
        let settings = &self.connection;
        if settings.timeout_secs == Some(0) {
            return Err(Error::config(format!(
                "{at}.timeout_secs must be greater than zero"
            )));
        }
        if let Some(url) = settings.base_url() {
            let field = format!("{at}.base_url");
            check_service_url(&field, url, production, settings.allow_insecure_http)?;
        }
        if settings.provider != AiProvider::OpenaiCompatible {
            return Ok(());
        }
        let model = non_blank(settings.model.as_deref());
        // The provider of `[ai]` is there without being asked for, so there it may be left out.
        let meant = self.name.is_some() || settings.api_key().is_some() || model.is_some();
        if settings.base_url().is_none() && meant {
            return Err(Error::config(format!(
                "{at}.base_url is required when {at}.provider is \"openai_compatible\""
            )));
        }
        if self.name.is_some() && model.is_none() {
            return Err(Error::config(format!(
                "{at}.model is required when {at}.provider is \"openai_compatible\""
            )));
        }
        Ok(())
    }
}

/// Whether `name` can name a provider: also as a part of an environment variable's name, where two
/// underscores separate.
fn is_provider_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.starts_with(|first: char| first.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && !name.contains("__")
        && !name.ends_with('_')
}

/// The most tokens one person uses with the site-owner assistant in a day when no setting says so.
pub const SITE_ASSISTANT_DAILY_TOKENS: u64 = 500_000;
/// With fewer left than this the site-owner assistant begins no answer, so a day's limit below it
/// would turn it off without saying so.
pub const SITE_ASSISTANT_LEAST_TOKENS: u64 = 30_000;

/// A class of site data, as the data policy for models tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataClass {
    /// Content every visitor may read.
    PublishedContent,
    /// Drafts, pending versions, and content only some may read.
    UnpublishedContent,
    /// Anything about a person: accounts, addresses, cards, what visitors sent, the logs.
    PersonalData,
    /// The site's configuration, without its secrets (which go to no model).
    Configuration,
    /// The source of installed packages.
    PackageSource,
}

impl DataClass {
    pub const ALL: [Self; 5] = [
        Self::PublishedContent,
        Self::UnpublishedContent,
        Self::PersonalData,
        Self::Configuration,
        Self::PackageSource,
    ];

    /// Its name in the settings.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PublishedContent => "published_content",
            Self::UnpublishedContent => "unpublished_content",
            Self::PersonalData => "personal_data",
            Self::Configuration => "configuration",
            Self::PackageSource => "package_source",
        }
    }
}

/// Which classes of site data a model provider may be sent; what is not listed is refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AiDataSettings {
    /// An outside provider (any, unless `ai.self_hosted` is set).
    pub outside: Vec<DataClass>,
    /// The site's own provider (`ai.self_hosted`).
    pub self_hosted: Vec<DataClass>,
}

impl Default for AiDataSettings {
    /// Neither unpublished content nor personal data, to anyone; the site's configuration, which
    /// tells how it is built and guarded, to its own provider alone. The source of packages goes
    /// to either: the package assistant works on it.
    fn default() -> Self {
        Self {
            outside: vec![DataClass::PublishedContent, DataClass::PackageSource],
            self_hosted: vec![
                DataClass::PublishedContent,
                DataClass::Configuration,
                DataClass::PackageSource,
            ],
        }
    }
}

impl AiSettings {
    /// The host of `base_url`, when one is given.
    pub fn base_host(&self) -> Option<String> {
        self.base_url().and_then(url_host).map(|(_, host)| host)
    }

    /// `base_url`, trimmed, when set and not blank.
    pub fn base_url(&self) -> Option<&str> {
        non_blank(self.base_url.as_deref())
    }

    /// `api_key`, trimmed, when set and not blank.
    pub fn api_key(&self) -> Option<&str> {
        non_blank(self.api_key.as_ref().map(SecretText::expose))
    }

    /// The provider `[ai]` itself describes.
    pub fn own_source(&self) -> ModelSource {
        let data = if self.self_hosted {
            &self.data.self_hosted
        } else {
            &self.data.outside
        };
        ModelSource {
            name: None,
            may_receive: data.clone(),
            connection: Self {
                providers: std::collections::BTreeMap::new(),
                ..self.clone()
            },
        }
    }

    /// The provider `name` of `[ai.providers]`.
    pub fn named_source(&self, name: &str) -> Result<ModelSource> {
        let Some(named) = self.providers.get(name) else {
            return Err(Error::config(format!(
                "there is no model provider `{name}`: describe it in [ai.providers.{name}]"
            )));
        };
        Ok(ModelSource {
            name: Some(name.to_owned()),
            may_receive: named.data.clone(),
            connection: Self {
                api_key: named.api_key.clone(),
                model: named.model.clone(),
                provider: named.provider,
                base_url: named.base_url.clone(),
                tool_calling: named.tool_calling,
                timeout_secs: named.timeout_secs,
                max_retries: named.max_retries,
                allow_insecure_http: named.allow_insecure_http,
                // The policy is the source's; read by itself, the connection allows nothing.
                data: AiDataSettings {
                    outside: Vec::new(),
                    self_hosted: Vec::new(),
                },
                ..Self::default()
            },
        })
    }

    /// Every provider: the one of `[ai]` itself, then the named ones.
    pub fn sources(&self) -> Vec<ModelSource> {
        let named = self.providers.keys();
        std::iter::once(self.own_source())
            .chain(named.filter_map(|name| self.named_source(name).ok()))
            .collect()
    }

    /// The name of the provider chosen for `user`; none: the one of `[ai]` itself.
    pub fn chosen(&self, user: ModelUser) -> Option<&str> {
        match user {
            ModelUser::SiteAssistant => self.site_assistant_provider.as_deref(),
            ModelUser::PluginAssistant => self.plugin_assistant_provider.as_deref(),
        }
    }

    /// The one provider `user` asks. There is no other: when it is not there, not usable or refuses,
    /// nobody else is asked in its place.
    pub fn source_for(&self, user: ModelUser) -> Result<ModelSource> {
        match self.chosen(user) {
            None => Ok(self.own_source()),
            Some(name) => self
                .named_source(name)
                .map_err(|error| Error::config(format!("{}: {error}", user.setting()))),
        }
    }

    /// The most tokens one person uses with the site-owner assistant in a day.
    pub fn site_assistant_daily_tokens(&self) -> u64 {
        self.site_assistant_daily_tokens
            .unwrap_or(SITE_ASSISTANT_DAILY_TOKENS)
    }

    fn validate(&self, production: bool) -> Result<()> {
        if self.site_assistant_daily_tokens() < SITE_ASSISTANT_LEAST_TOKENS {
            return Err(Error::config(format!(
                "ai.site_assistant_daily_tokens must be at least {SITE_ASSISTANT_LEAST_TOKENS}: \
                 one answer may take that many. Turn the assistant off with ai.site_assistant = \
                 false"
            )));
        }
        if self.self_hosted && self.base_url().is_none() {
            return Err(Error::config(
                "ai.self_hosted needs ai.base_url: without it requests go to the provider's own \
                 servers",
            ));
        }
        if let Some(name) = self.providers.keys().find(|name| !is_provider_name(name)) {
            return Err(Error::config(format!(
                "ai.providers: `{name}` cannot name a provider: use at most 32 small letters, \
                 digits and single underscores, beginning with a letter"
            )));
        }
        for source in self.sources() {
            source.validate(production)?;
        }
        for user in ModelUser::ALL {
            self.source_for(user)?;
        }
        Ok(())
    }
}

/// Server-side rendering of public pages through a local render service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SsrSettings {
    /// Render public pages on the server. Off by default; pages then render in the browser.
    pub enabled: bool,
    /// Origin of the render service; pages are posted to `{url}/render`.
    pub url: String,
    /// Wall-clock limit for one render, in milliseconds. A slower render falls back to
    /// client rendering.
    pub timeout_ms: u64,
    /// Largest accepted render response.
    pub max_response_bytes: u64,
    /// Consecutive failures after which the service is skipped for `cooldown_ms`.
    pub failure_threshold: u32,
    /// How long rendering stays off after `failure_threshold` consecutive failures.
    pub cooldown_ms: u64,
    /// Permit a plain-`http` `url` on a non-loopback host in production.
    pub allow_insecure_http: bool,
}

impl Default for SsrSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            url: "http://127.0.0.1:13714".to_owned(),
            timeout_ms: 1_500,
            max_response_bytes: 2 * 1024 * 1024,
            failure_threshold: 3,
            cooldown_ms: 30_000,
            allow_insecure_http: false,
        }
    }
}

impl SsrSettings {
    fn validate(&self, production: bool) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        if self.timeout_ms == 0 || self.max_response_bytes == 0 || self.failure_threshold == 0 {
            return Err(Error::config(
                "ssr.timeout_ms, ssr.max_response_bytes and ssr.failure_threshold must be greater than zero",
            ));
        }
        check_service_url(
            "ssr.url",
            self.url.trim(),
            production,
            self.allow_insecure_http,
        )
    }
}

fn non_blank(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// The host of an `http(s)://host[:port][/path]` URL, without brackets, lower-cased.
fn url_host(url: &str) -> Option<(bool, String)> {
    let (https, rest) = if let Some(rest) = url.strip_prefix("https://") {
        (true, rest)
    } else {
        (false, url.strip_prefix("http://")?)
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let host = if let Some(bracketed) = authority.strip_prefix('[') {
        bracketed.split_once(']')?.0
    } else {
        authority.split(':').next().unwrap_or_default()
    };
    (!host.is_empty()).then(|| (https, host.to_ascii_lowercase()))
}

/// Whether `host` is the local machine.
pub fn is_loopback_host(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// The one rule for URLs of services the server calls (model APIs, the render service):
/// absolute `http(s)` with a host and no credentials; plain `http` in production only to
/// loopback or when explicitly allowed.
fn check_service_url(field: &str, url: &str, production: bool, allow_insecure: bool) -> Result<()> {
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(Error::config(format!(
            "{field} must not contain whitespace"
        )));
    }
    let Some((https, host)) = url_host(url) else {
        return Err(Error::config(format!(
            "{field} must be an http:// or https:// URL with a host and no credentials"
        )));
    };
    if production && !https && !allow_insecure && !is_loopback_host(&host) {
        return Err(Error::config(format!(
            "{field} uses plain http to a non-loopback host, which is not permitted in production; use https or set allow_insecure_http"
        )));
    }
    Ok(())
}

/// Background jobs (`[jobs]`): the workers and scheduler `corlith serve` runs, the queues
/// they serve, how long finished jobs are kept and the limits on unfinished ones.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct JobsSettings {
    /// Run workers and the scheduler inside `corlith serve`. Turn off to run them in
    /// separate processes (`corlith jobs work`).
    pub workers: bool,
    /// The queues a worker serves, with how many of their jobs run at once in one process.
    pub queues: std::collections::BTreeMap<String, usize>,
    /// How often an idle queue looks for due jobs, in milliseconds.
    pub poll_interval_ms: u64,
    /// How long a claimed job is valid without renewal, in seconds.
    pub lease_secs: u64,
    /// How often running jobs renew their lease, in seconds (at most half the lease).
    pub heartbeat_secs: u64,
    /// How often schedules are checked, in seconds.
    pub schedule_interval_secs: u64,
    /// How often expired leases are recovered, in seconds.
    pub recovery_interval_secs: u64,
    /// On shutdown, how long running jobs may take to finish before they are handed back,
    /// in seconds.
    pub shutdown_grace_secs: u64,
    /// How often the plugin maintenance schedule runs (releases that finished their soak
    /// period are activated), in seconds.
    pub maintenance_interval_secs: u64,
    /// Attempts before a job is dead, unless the job says otherwise.
    pub max_attempts: u32,
    /// Wall-clock limit of one attempt, in seconds.
    pub timeout_secs: u64,
    /// Largest serialized payload anyone may enqueue.
    pub max_payload_bytes: usize,
    pub retention: JobRetentionSettings,
    pub quotas: JobQuotaSettings,
}

/// How long finished jobs are kept (`[jobs.retention]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct JobRetentionSettings {
    pub succeeded_hours: u64,
    pub dead_days: u64,
    pub cancelled_hours: u64,
    /// Most succeeded jobs kept per job type, whatever their age.
    pub max_succeeded_per_type: u64,
}

/// Limits on unfinished jobs (`[jobs.quotas]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct JobQuotaSettings {
    /// Unfinished jobs one module may have at once.
    pub module_max_pending: u64,
    /// Unfinished jobs one sandboxed package may have at once.
    pub package_max_pending: u64,
    /// Largest payload a sandboxed package may enqueue, in bytes.
    pub package_max_payload_bytes: usize,
}

impl Default for JobsSettings {
    fn default() -> Self {
        Self {
            workers: true,
            // `mail_resets`: password-reset requests have their own lane, so slow mail on
            // `mail` never holds the workers that send them (eighth review Y1); four at once,
            // so one slow relay transaction does not hold it either (ninth review Z2).
            // `backups`: a scheduled backup may take hours, and holds no place of the others.
            queues: [
                ("default", 4),
                ("backups", 1),
                ("mail", 2),
                ("mail_resets", 4),
                ("packages", 2),
                // What plugins could not be told at once: apart from the jobs they made.
                ("notifications", 2),
            ]
            .into_iter()
            .map(|(name, concurrency)| (name.to_owned(), concurrency))
            .collect(),
            poll_interval_ms: 1_000,
            lease_secs: 60,
            heartbeat_secs: 15,
            schedule_interval_secs: 5,
            recovery_interval_secs: 30,
            shutdown_grace_secs: 30,
            maintenance_interval_secs: 15,
            max_attempts: 5,
            timeout_secs: 300,
            max_payload_bytes: 256 * 1024,
            retention: JobRetentionSettings::default(),
            quotas: JobQuotaSettings::default(),
        }
    }
}

impl Default for JobRetentionSettings {
    fn default() -> Self {
        Self {
            succeeded_hours: 24,
            dead_days: 30,
            cancelled_hours: 24,
            max_succeeded_per_type: 10_000,
        }
    }
}

impl Default for JobQuotaSettings {
    fn default() -> Self {
        Self {
            module_max_pending: 100_000,
            package_max_pending: 1_000,
            package_max_payload_bytes: 64 * 1024,
        }
    }
}

/// The longest queue concurrency accepted.
const MAX_QUEUE_CONCURRENCY: usize = 1_024;

impl JobsSettings {
    fn validate(&self) -> Result<()> {
        if self.queues.is_empty() {
            return Err(Error::config("jobs.queues must name at least one queue"));
        }
        for (name, concurrency) in &self.queues {
            let valid = !name.is_empty()
                && name.len() <= 64
                && name.starts_with(|c: char| c.is_ascii_lowercase())
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            if !valid {
                return Err(Error::config(format!(
                    "jobs.queues: `{name}` must be lower-case snake_case, at most 64 characters"
                )));
            }
            if *concurrency == 0 || *concurrency > MAX_QUEUE_CONCURRENCY {
                return Err(Error::config(format!(
                    "jobs.queues.{name} must be between 1 and {MAX_QUEUE_CONCURRENCY}"
                )));
            }
        }
        let positive = [
            ("poll_interval_ms", self.poll_interval_ms),
            ("lease_secs", self.lease_secs),
            ("heartbeat_secs", self.heartbeat_secs),
            ("schedule_interval_secs", self.schedule_interval_secs),
            ("recovery_interval_secs", self.recovery_interval_secs),
            ("maintenance_interval_secs", self.maintenance_interval_secs),
            ("timeout_secs", self.timeout_secs),
            ("max_attempts", u64::from(self.max_attempts)),
            ("max_payload_bytes", self.max_payload_bytes as u64),
            ("quotas.module_max_pending", self.quotas.module_max_pending),
            (
                "quotas.package_max_pending",
                self.quotas.package_max_pending,
            ),
            (
                "quotas.package_max_payload_bytes",
                self.quotas.package_max_payload_bytes as u64,
            ),
        ];
        if let Some((name, _)) = positive.iter().find(|(_, value)| *value == 0) {
            return Err(Error::config(format!(
                "jobs.{name} must be greater than zero"
            )));
        }
        if self.heartbeat_secs * 2 > self.lease_secs {
            return Err(Error::config(
                "jobs.heartbeat_secs must be at most half of jobs.lease_secs",
            ));
        }
        if self.max_attempts > 100 {
            return Err(Error::config("jobs.max_attempts must be at most 100"));
        }
        let keep = [
            ("succeeded_hours", self.retention.succeeded_hours),
            ("dead_days", self.retention.dead_days),
            ("cancelled_hours", self.retention.cancelled_hours),
            (
                "max_succeeded_per_type",
                self.retention.max_succeeded_per_type,
            ),
        ];
        if let Some((name, _)) = keep.iter().find(|(_, value)| *value == 0) {
            return Err(Error::config(format!(
                "jobs.retention.{name} must be greater than zero"
            )));
        }
        Ok(())
    }
}

/// Which backend `[cache]` builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheBackendSetting {
    /// Nothing is cached.
    None,
    /// This process only; correct for a single instance.
    Memory,
    /// The shared database only.
    Database,
    /// Memory in front of the database: correct for several instances (the default).
    #[default]
    Chain,
}

/// Tag-invalidated caching (`[cache]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CacheSettings {
    pub backend: CacheBackendSetting,
    /// Memory tier: most entries.
    pub memory_max_entries: u64,
    /// Memory tier: most bytes.
    pub memory_max_bytes: u64,
    /// Memory tier: largest single entry, in bytes.
    pub memory_max_entry_bytes: u64,
    /// Chain backend: how long, in milliseconds, another instance's memory tier may serve an
    /// entry after it was invalidated (0 checks the database on every read).
    pub sync_interval_ms: u64,
    /// How long a computation waits for another computing the same key, in milliseconds.
    pub flight_timeout_ms: u64,
    /// Pruning compacts tag versions older than this, in seconds.
    pub tag_retention_secs: u64,
    /// Cache the rendered props of public pages for anonymous visitors.
    pub pages: bool,
    /// How long a cached public page may be reused at most, in seconds.
    pub page_ttl_secs: u32,
    /// The longest `Cache-Control: max-age` public pages may carry, in seconds. 0 (the
    /// default) tells every HTTP cache to revalidate: pages are never reused without
    /// asking the server, so an unpublished page cannot linger in a browser.
    pub page_http_max_age_secs: u32,
    /// Every write moves the epoch that is part of every page's cache key, so the pages cached
    /// before it can never be found again. They are deleted (at most this often, in seconds; 0:
    /// whenever the epoch has moved) instead of waiting for the hourly prune, so a full database
    /// tier never refuses new pages (fifth review V8).
    pub page_evict_interval_secs: u64,
}

impl Default for CacheSettings {
    fn default() -> Self {
        Self {
            backend: CacheBackendSetting::default(),
            memory_max_entries: 10_000,
            memory_max_bytes: 64 * 1024 * 1024,
            memory_max_entry_bytes: 1024 * 1024,
            sync_interval_ms: 1_000,
            flight_timeout_ms: 10_000,
            tag_retention_secs: 7 * 24 * 3600,
            pages: true,
            page_ttl_secs: 300,
            page_http_max_age_secs: 0,
            page_evict_interval_secs: 10,
        }
    }
}

impl CacheSettings {
    fn validate(&self) -> Result<()> {
        let positive = [
            ("memory_max_entries", self.memory_max_entries),
            ("memory_max_bytes", self.memory_max_bytes),
            ("memory_max_entry_bytes", self.memory_max_entry_bytes),
            ("flight_timeout_ms", self.flight_timeout_ms),
            ("tag_retention_secs", self.tag_retention_secs),
            ("page_ttl_secs", u64::from(self.page_ttl_secs)),
        ];
        if let Some((name, _)) = positive.iter().find(|(_, value)| *value == 0) {
            return Err(Error::config(format!(
                "cache.{name} must be greater than zero"
            )));
        }
        if self.memory_max_entry_bytes > self.memory_max_bytes {
            return Err(Error::config(
                "cache.memory_max_entry_bytes must not exceed cache.memory_max_bytes",
            ));
        }
        if self.page_http_max_age_secs > self.page_ttl_secs {
            return Err(Error::config(
                "cache.page_http_max_age_secs must not exceed cache.page_ttl_secs",
            ));
        }
        Ok(())
    }
}

/// Whether anyone may sign up for an account (`accounts.registration`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Registration {
    /// Accounts are created by administrators only; the sign-up pages do not exist.
    #[default]
    Closed,
    /// Anyone may sign up; the address is confirmed by mail before the account can be used.
    Open,
}

/// Account self-service (`[accounts]`): public sign-up and password reset. Both send mail
/// ([`MailSection`]); registration is off unless the site opens it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountSettings {
    /// Public sign-up with email verification. Off by default; `open` needs a mail
    /// transport (`mail.transport = "smtp"`).
    pub registration: Registration,
    /// Password reset by mail. On by default, and available only while a mail transport is
    /// configured.
    pub password_reset: bool,
}

impl Default for AccountSettings {
    fn default() -> Self {
        Self {
            registration: Registration::Closed,
            password_reset: true,
        }
    }
}

/// The `[mail]` section, as the settings file holds it. Its meaning (`MailSettings`) belongs
/// to the `corlith-mail` crate, which depends on this one, so the kernel reads it from here
/// and validates it at startup. The password is never shown (`Debug`, `Serialize`).
#[derive(Clone, PartialEq, Default, Deserialize)]
#[serde(transparent)]
pub struct MailSection(serde_json::Map<String, serde_json::Value>);

impl MailSection {
    /// The section as a JSON object, for the mail crate to parse.
    pub fn to_value(&self) -> serde_json::Value {
        serde_json::Value::Object(self.0.clone())
    }

    /// The named setting, if present.
    pub fn get(&self, key: &str) -> Option<&serde_json::Value> {
        self.0.get(key)
    }

    fn redacted(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut map = self.0.clone();
        if let Some(password) = map.get_mut("password") {
            *password = serde_json::Value::String("[redacted]".to_owned());
        }
        map
    }
}

impl std::fmt::Debug for MailSection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("MailSection")
            .field(&self.redacted())
            .finish()
    }
}

impl Serialize for MailSection {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        self.redacted().serialize(serializer)
    }
}

/// The `[media]` section, as the settings file holds it. Its meaning (`MediaSettings`)
/// belongs to the `corlith-media` crate, which depends on this one, so the kernel reads it
/// from here and validates it at startup (unknown keys are refused there). The object
/// store's secret key is never shown (`Debug`, `Serialize`).
#[derive(Clone, PartialEq, Default, Deserialize)]
#[serde(transparent)]
pub struct MediaSection(serde_json::Map<String, serde_json::Value>);

impl MediaSection {
    /// The section as a JSON object, for the media crate to parse.
    pub fn to_value(&self) -> serde_json::Value {
        serde_json::Value::Object(self.0.clone())
    }

    /// The named setting, if present.
    pub fn get(&self, key: &str) -> Option<&serde_json::Value> {
        self.0.get(key)
    }

    fn redacted(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut map = self.0.clone();
        if let Some(secret) = map
            .get_mut("s3")
            .and_then(serde_json::Value::as_object_mut)
            .and_then(|s3| s3.get_mut("secret_access_key"))
        {
            *secret = serde_json::Value::String("[redacted]".to_owned());
        }
        map
    }
}

impl std::fmt::Debug for MediaSection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("MediaSection")
            .field(&self.redacted())
            .finish()
    }
}

impl Serialize for MediaSection {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        self.redacted().serialize(serializer)
    }
}

/// The complete, typed configuration of an installation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Settings {
    pub app: AppSettings,
    pub http: HttpSettings,
    pub database: DatabaseSettings,
    pub plugins: PluginSettings,
    pub assets: AssetSettings,
    pub storage: StorageSettings,
    pub ai: AiSettings,
    pub ssr: SsrSettings,
    pub jobs: JobsSettings,
    pub cache: CacheSettings,
    pub accounts: AccountSettings,
    pub mail: MailSection,
    pub text: TextSettings,
    /// Files and media (`corlith_kernel::media`); the local files directory is
    /// `storage.files_dir`.
    pub media: MediaSection,
    /// The web API (`corlith_kernel::api`).
    pub api: ApiSettings,
    /// Backups made with `corlith backup`, and by the site itself on a schedule.
    pub backup: BackupSettings,
    /// What the site does about requests that wait for a person's decision.
    pub approvals: ApprovalSettings,
    /// Whether this site is a preview of another one (`corlith preview`).
    pub preview: PreviewSettings,
}

/// What makes a site a preview (`[preview]`): with a name it sends no mail, asks no other server
/// for anything, runs no schedule that acts on content or on the world, and is not indexed by
/// search engines (`corlith_kernel::preview`). `corlith preview` sets it; a copy made by hand may
/// have it too.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PreviewSettings {
    /// What the preview is called: the administration shows it on every page. Unset: this site is
    /// no preview.
    pub name: Option<String>,
    /// The file that says what the preview held when it was made. `corlith preview` writes it.
    pub made_from: Option<PathBuf>,
}

impl PreviewSettings {
    /// Whether the site is a preview.
    pub fn is_on(&self) -> bool {
        self.name.is_some()
    }
}

/// Backups (`[backup]`; see `docs/guide/self-hosting.md`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BackupSettings {
    /// The secret (at least 64 hexadecimal digits: 32 bytes) backups are encrypted with, and
    /// without which they cannot be read. Unset, backups are written as they are and anybody who
    /// has one reads the whole site. Keep a copy apart from the backups. Never logged.
    pub key: Option<SecretText>,
    /// Backups the site makes by itself. Off until `when` is set.
    pub schedule: BackupScheduleSettings,
}

/// What is in a backup made on a schedule.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupContents {
    /// Everything, so that the site can be put back.
    #[default]
    Whole,
    /// A copy without personal data (`corlith backup sanitise`): it does not bring the site back.
    Sanitised,
}

/// Backups the site makes by itself (`[backup.schedule]`; `corlith_kernel::backup::schedule`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BackupScheduleSettings {
    /// When, as a cron expression: `0 3 * * *` is every night at three. Unset: never.
    pub when: Option<String>,
    /// The time zone of `when` (`Europe/Paris`). Unset: UTC.
    pub time_zone: Option<String>,
    /// The directory backups are written to. It must be there already and must not be one a web
    /// server serves. Either this or `bucket`.
    pub dir: Option<PathBuf>,
    /// The object storage backups are written to instead.
    pub bucket: Option<BackupBucketSettings>,
    /// With `bucket`: the directory on this server a backup is written in before it is sent. An
    /// absolute path; it must be there already and is held to the rule of `dir`. Unset: a
    /// directory `backup-work` beside `storage.files_dir`, which is made. With `dir`, backups are
    /// written there.
    pub work_dir: Option<PathBuf>,
    /// How many are kept: the newest ones. Unset, without `keep_days`: 7.
    pub keep: Option<u32>,
    /// For how many days each is kept, instead of `keep`. The newest one always is.
    pub keep_days: Option<u32>,
    pub contents: BackupContents,
    /// Write whole backups although there is no `backup.key`: whoever has one of the files then
    /// has the whole site.
    pub unencrypted: bool,
}

/// How many backups are kept when no setting says so.
pub const BACKUPS_KEPT: u32 = 7;

impl BackupScheduleSettings {
    pub fn is_on(&self) -> bool {
        self.when.is_some()
    }

    fn validate(&self, has_key: bool) -> Result<()> {
        if !self.is_on() {
            return Ok(());
        }
        let wrong = |what: &str| Err(Error::config(format!("backup.schedule: {what}")));
        match (&self.dir, &self.bucket) {
            (None, None) => return wrong("say where backups go: set dir, or bucket"),
            (Some(_), Some(_)) => return wrong("set dir or bucket, not both"),
            (Some(dir), None) if !dir.is_absolute() => {
                return wrong("dir must be an absolute path");
            }
            (None, Some(bucket)) => bucket.validate()?,
            _ => {}
        }
        match &self.work_dir {
            Some(_) if self.dir.is_some() => {
                return wrong("work_dir goes with bucket: with dir, backups are written there");
            }
            Some(work) if !work.is_absolute() => {
                return wrong("work_dir must be an absolute path");
            }
            _ => {}
        }
        if self.keep.is_some() && self.keep_days.is_some() {
            return wrong("set keep or keep_days, not both");
        }
        if self.keep == Some(0) || self.keep_days == Some(0) {
            return wrong("keep and keep_days must be at least 1");
        }
        if self.contents == BackupContents::Whole && !has_key && !self.unencrypted {
            return wrong(
                "whole backups hold everything, password hashes and private files too, and there \
                 is no backup.key to encrypt them with. Set backup.key (openssl rand -hex 32 makes \
                 one), or unencrypted = true if they are to be readable by whoever has the files, \
                 or contents = \"sanitised\" for copies without personal data",
            );
        }
        Ok(())
    }
}

/// An S3-compatible bucket for backups. Give the credentials in the environment
/// (`CORLITH_BACKUP__SCHEDULE__BUCKET__ACCESS_KEY_ID`, `…__SECRET_ACCESS_KEY`). Never logged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackupBucketSettings {
    /// Such as `https://s3.eu-west-1.amazonaws.com`.
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    /// What stands before every name, such as `example-org`.
    #[serde(default)]
    pub prefix: String,
    pub access_key_id: SecretText,
    pub secret_access_key: SecretText,
    /// Address the bucket as a host name instead of the first part of the path.
    #[serde(default)]
    pub virtual_hosted_style: bool,
    /// Allow a plain `http://` endpoint, on a private network.
    #[serde(default)]
    pub allow_http: bool,
    /// How long one request may take, seconds: each sends at most a few megabytes.
    #[serde(default = "BackupBucketSettings::default_timeout")]
    pub timeout_secs: u64,
}

impl BackupBucketSettings {
    fn default_timeout() -> u64 {
        120
    }

    fn validate(&self) -> Result<()> {
        // It is shown as the place backups go to.
        if self.endpoint.contains(['@', '?', '#']) {
            return Err(Error::config(
                "backup.schedule.bucket.endpoint holds more than an address: credentials have \
                 settings of their own",
            ));
        }
        for (name, value) in [
            ("region", self.region.as_str()),
            ("bucket", self.bucket.as_str()),
            ("access_key_id", self.access_key_id.expose()),
            ("secret_access_key", self.secret_access_key.expose()),
        ] {
            if value.trim().is_empty() {
                return Err(Error::config(format!(
                    "backup.schedule.bucket.{name} must not be empty"
                )));
            }
        }
        Ok(())
    }
}

/// What the site does about requests that wait for a person (`[approvals]`;
/// `corlith_kernel::governance::approval_notices`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ApprovalSettings {
    /// Whether those who may decide a request are told of it by mail. On by default: there is
    /// nothing to tell until a person turns requests on (`approval.enable`).
    pub notices: bool,
    /// The least time between two such messages to one person, minutes: what comes in between is
    /// in the next one.
    pub notice_interval_minutes: u32,
}

impl Default for ApprovalSettings {
    fn default() -> Self {
        Self {
            notices: true,
            notice_interval_minutes: 60,
        }
    }
}

impl ApprovalSettings {
    fn validate(&self) -> Result<()> {
        if !(5..=7 * 24 * 60).contains(&self.notice_interval_minutes) {
            return Err(Error::config(
                "approvals.notice_interval_minutes must be from 5 minutes to a week (10080)",
            ));
        }
        Ok(())
    }
}

/// Whether `key` is a secret of at least 32 bytes, in hexadecimal digits.
fn is_long_hex(key: &str) -> bool {
    key.len() >= 64
        && key.len().is_multiple_of(2)
        && key.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// The web API (`[api]`; see `corlith_kernel::api` and `docs/guide/web-api.md`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ApiSettings {
    /// Whether `/api/v1/…` answers at all. Off by default: the API is a second way in, so
    /// a site opens it deliberately (tokens can be made either way).
    pub enabled: bool,
    /// Origins (`https://app.example.org`) whose pages may call the API from a browser with
    /// a token. Empty (the default): no cross-origin calls. `*` is refused, and the session
    /// cookie is never accepted from another origin. Checked at startup by the kernel.
    pub cors_origins: Vec<String>,
    /// Requests per minute one credential (an API token, or a signed-in session's account)
    /// may make, per server process.
    pub requests_per_minute: u32,
    /// Requests per minute one client address (IPv4 address or IPv6 /64) may make, whatever
    /// credentials it uses, per server process.
    pub client_requests_per_minute: u32,
    /// Largest request body the API reads, in bytes (at most the site's body limit).
    pub max_body_bytes: usize,
}

impl Default for ApiSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            cors_origins: Vec::new(),
            requests_per_minute: 600,
            client_requests_per_minute: 1200,
            max_body_bytes: 1024 * 1024,
        }
    }
}

impl ApiSettings {
    fn validate(&self) -> Result<()> {
        if self.requests_per_minute == 0 || self.client_requests_per_minute == 0 {
            return Err(Error::config(
                "api.requests_per_minute and api.client_requests_per_minute must be greater than zero",
            ));
        }
        if !(1024..=64 * 1024 * 1024).contains(&self.max_body_bytes) {
            return Err(Error::config(
                "api.max_body_bytes must be from 1 KiB to 64 MiB",
            ));
        }
        Ok(())
    }
}

/// Text formats (`[text]`; see `corlith_kernel::text`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TextSettings {
    /// Hosts (`name` or `name:port`, lower case) whose HTTPS images formatted text may
    /// show besides the site's own. They are added to the content security policy's
    /// `img-src`, and a text format may allow images only from hosts listed here. Empty
    /// (the default): images only from the site itself.
    pub image_hosts: Vec<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            name: brand::NAME.to_owned(),
            base_url: "http://localhost:8080".to_owned(),
            environment: Environment::Development,
            secret_key: String::new(),
            allow_insecure_base_url: false,
        }
    }
}

impl Default for HttpSettings {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:8080".to_owned(),
            trusted_proxies: Vec::new(),
            trust_public_proxy_ranges: false,
            trust_wide_internal_proxy_ranges: false,
            behind_proxy: None,
        }
    }
}

impl Default for DatabaseSettings {
    fn default() -> Self {
        Self {
            url: "sqlite://storage/corlith.db".to_owned(),
            max_connections: 10,
            connect_timeout_secs: 10,
            owner_url: None,
            runtime_role: None,
        }
    }
}

impl Default for PluginSettings {
    fn default() -> Self {
        Self {
            install_gate: InstallGateSetting::StageSecurityCritical,
            dir: PathBuf::from("storage/plugins"),
            allow_unsigned: false,
            trusted_keys: Vec::new(),
            revoked_keys: Vec::new(),
            fuel_per_call: 500_000_000,
            max_memory_bytes: 64 * 1024 * 1024,
            call_timeout_ms: 2_000,
            release_age: ReleaseAgeSettings::default(),
            quotas: PluginQuotaSettings::default(),
            ledger_key: None,
            allow_unauthenticated_ledger: false,
            trust_official_publisher: true,
            catalogue: CatalogueSettings::default(),
            official: OfficialKeys::default(),
        }
    }
}

/// Where the frontend's files are when no setting says so: under the working directory, else beside
/// the program, as a release archive has them.
fn default_build_dir() -> PathBuf {
    let usual = PathBuf::from("public/build");
    if usual.is_dir() {
        return usual;
    }
    let program = std::env::current_exe().and_then(std::fs::canonicalize);
    let beside = program
        .ok()
        .and_then(|program| Some(program.parent()?.join(&usual)));
    beside.filter(|dir| dir.is_dir()).unwrap_or(usual)
}

impl Default for AssetSettings {
    fn default() -> Self {
        Self {
            build_dir: default_build_dir(),
            dev_server_url: None,
        }
    }
}

impl Default for StorageSettings {
    fn default() -> Self {
        Self {
            files_dir: PathBuf::from("storage/files"),
        }
    }
}

impl Settings {
    /// Settings that are set but have no effect (to be reported at startup).
    pub fn ignored(&self) -> Vec<&'static str> {
        let mut ignored = Vec::new();
        if !self.app.secret_key.is_empty() {
            ignored.push("app.secret_key");
        }
        ignored
    }

    /// Load from `corlith.toml` in the working directory (if present) and the environment.
    pub fn load() -> Result<Self> {
        Self::load_from(Path::new(brand::SETTINGS_FILE))
    }

    /// Load from a specific file (which may be absent) and the environment.
    pub fn load_from(file: &Path) -> Result<Self> {
        checked(Figment::from(Toml::file(file)).merge(Env::prefixed(brand::ENV_PREFIX).split("__")))
    }

    /// Reject configurations that are unsafe or unusable.
    pub fn validate(&self) -> Result<()> {
        if self.app.base_url.ends_with('/') {
            return Err(Error::config("app.base_url must not end with a slash"));
        }
        if self.database.url.is_empty() {
            return Err(Error::config("database.url is required"));
        }
        if self.database.max_connections == 0 || self.database.connect_timeout_secs == 0 {
            return Err(Error::config(
                "database.max_connections and database.connect_timeout_secs must be greater than zero",
            ));
        }
        if self.plugins.fuel_per_call == 0
            || self.plugins.max_memory_bytes == 0
            || self.plugins.call_timeout_ms == 0
        {
            return Err(Error::config("plugin limits must be greater than zero"));
        }
        self.database.validate_roles()?;
        self.plugins.release_age.validate()?;
        self.plugins.catalogue.validate()?;
        if let Some(key) = &self.plugins.ledger_key
            && !is_long_hex(key.expose().trim())
        {
            return Err(Error::config(
                "plugins.ledger_key must be at least 64 hexadecimal digits (corlith plugin ledger-key generate makes one)",
            ));
        }
        if let Some(key) = &self.backup.key
            && !is_long_hex(key.expose().trim())
        {
            return Err(Error::config(
                "backup.key must be at least 64 hexadecimal digits (openssl rand -hex 32 makes one)",
            ));
        }
        self.backup.schedule.validate(self.backup.key.is_some())?;
        self.approvals.validate()?;
        for key in &self.plugins.revoked_keys {
            let key = key.trim();
            if key.len() != 64 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(Error::config(format!(
                    "plugins.revoked_keys: `{key}` is not a publisher key (64 hex digits)"
                )));
            }
        }
        self.http.validate_proxies()?;
        let production = self.app.environment.is_production();
        self.ai.validate(production)?;
        self.ssr.validate(production)?;
        self.jobs.validate()?;
        self.cache.validate()?;
        self.api.validate()?;
        if production {
            // The built-in defaults describe a developer machine; production must say
            // where it runs and which database it uses.
            let defaults = Settings::default();
            // With the allowance for plain http the default may be what somebody chose; whether it
            // was given at all is asked where the settings are read (`checked`).
            if self.app.base_url == defaults.app.base_url && !self.app.allow_insecure_base_url {
                return Err(no_base_url());
            }
            if self.database.is_memory_sqlite() {
                return Err(Error::config(
                    "database.url must not be an in-memory SQLite database in production: \
                     its data would be lost when the server stops",
                ));
            }
            if self.plugins.allow_unsigned {
                return Err(Error::config(
                    "plugins.allow_unsigned is not permitted in production",
                ));
            }
            if self.assets.dev_server_url.is_some() {
                return Err(Error::config(
                    "assets.dev_server_url is not permitted in production",
                ));
            }
            self.http.proxy_decision()?;
            if !self.app.base_url.starts_with("https://") && !self.app.allow_insecure_base_url {
                return Err(Error::config(
                    "app.base_url must be an https:// URL in production: password-reset and \
                     sign-up links are built from it and carry one-time tokens, which anyone on \
                     the path could read and redeem over plain http. Serve the site over https, \
                     or set app.allow_insecure_base_url = true to accept that risk",
                ));
            }
            if let Some(key) = &self.plugins.ledger_key
                && is_placeholder_key(key.expose().trim())
            {
                return Err(Error::config(
                    "plugins.ledger_key is a throwaway key published for the end-to-end test \
                     stacks, not a secret: generate a real one with corlith plugin ledger-key \
                     generate",
                ));
            }
        }
        Ok(())
    }
}

/// Ledger keys published in this repository for throwaway test stacks (the end-to-end compose
/// files used to carry this one; `cargo xtask e2e` now generates a key per run): anyone can
/// read them, so they never authenticate a production ledger (seventh review X12).
pub const PUBLISHED_TEST_LEDGER_KEYS: &[&str] =
    &["e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0"];

/// Whether `key` is one of the [`PUBLISHED_TEST_LEDGER_KEYS`] (in any letter case).
fn is_placeholder_key(key: &str) -> bool {
    PUBLISHED_TEST_LEDGER_KEYS
        .iter()
        .any(|published| published.eq_ignore_ascii_case(key))
}

/// What the settings of a site that is still to be set up are given already, by the environment or
/// a settings file: `corlith setup` asks only for the rest.
#[derive(Debug, Clone)]
pub struct Given(Figment);

impl Given {
    /// The settings file `file`, if it is there, and the environment.
    pub fn read(file: &Path) -> Self {
        let env = Env::prefixed(brand::ENV_PREFIX).split("__");
        Self(Figment::from(Toml::file(file)).merge(env))
    }

    /// The settings `text` (TOML) alone.
    pub fn text(text: &str) -> Self {
        Self(Figment::from(Toml::string(text)))
    }

    /// Whether `key` (`database.url`) is given.
    pub fn has(&self, key: &str) -> bool {
        self.0.find_value(key).is_ok()
    }

    /// The defaults with what is given. Not checked: something may still be missing.
    pub fn draft(&self) -> Result<Settings> {
        Figment::from(Serialized::defaults(Settings::default()))
            .merge(self.0.clone())
            .extract()
            .map_err(|error| Error::config(error.to_string()))
    }

    /// The settings a site has whose settings file holds `written`, checked as at its start: what
    /// is given wins, as the environment does.
    pub fn with(&self, written: &str) -> Result<Settings> {
        checked(Figment::from(Toml::string(written)).merge(self.0.clone()))
    }
}

/// Answers of the type `T` from `file` (TOML), if one is named, and the environment variables
/// that begin with `prefix` (`__` between levels), which win. What a variable holds is text, as it
/// stands there: `0123`, `[a]` and `2024.10` are nothing else.
pub fn answers<T: serde::de::DeserializeOwned>(file: Option<&Path>, prefix: &str) -> Result<T> {
    let mut found = Figment::new();
    if let Some(file) = file {
        if !file.is_file() {
            return Err(Error::config(format!("{} is not a file", file.display())));
        }
        found = found.merge(Toml::file_exact(file));
    }
    for (key, answer) in Env::prefixed(prefix).split("__").iter() {
        found = found.merge((key.as_str(), answer));
    }
    found
        .extract()
        .map_err(|error| Error::config(error.to_string()))
}

fn no_base_url() -> Error {
    Error::config(
        "app.base_url must be set in production (CORLITH_APP__BASE_URL): the public URL of the site",
    )
}

/// The defaults with what is `given`, checked.
fn checked(given: Figment) -> Result<Settings> {
    let has_address = given.find_value("app.base_url").is_ok();
    let settings: Settings = Figment::from(Serialized::defaults(Settings::default()))
        .merge(given)
        .extract()
        .map_err(|error| Error::config(error.to_string()))?;
    settings.validate()?;
    if settings.app.environment.is_production() && !has_address {
        return Err(no_base_url());
    }
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from_toml(toml: &str) -> Result<Settings> {
        checked(Figment::from(Toml::string(toml)))
    }

    #[test]
    fn scheduled_backups_say_where_and_whether_they_are_open_to_read() {
        let dir = if cfg!(windows) {
            "C:/backups"
        } else {
            "/backups"
        };
        let key = format!("[backup]\nkey = \"{}\"\n", "ab".repeat(32));
        let on = format!("[backup.schedule]\nwhen = \"0 3 * * *\"\ndir = \"{dir}\"\n");
        assert!(!Settings::default().backup.schedule.is_on());
        // Without a key they are only written if somebody says so.
        let refused = from_toml(&on).expect_err("open to read").to_string();
        assert!(refused.contains("unencrypted"), "{refused}");
        for more in ["unencrypted = true", "contents = \"sanitised\""] {
            from_toml(&format!("{on}{more}")).expect(more);
        }
        from_toml(&format!("{key}{on}")).expect("with a key");
        let bucket = "[backup.schedule.bucket]\nregion = \"r\"\nbucket = \"b\"\n\
                      access_key_id = \"AKID\"\nsecret_access_key = \"very-secret\"\n";
        let when = "[backup.schedule]\nwhen = \"0 3 * * *\"\n";
        let good = format!("{key}{when}{bucket}endpoint = \"https://s3.example.com\"");
        let settings = from_toml(&good).expect("a bucket");
        let shown = format!(
            "{settings:?} {}",
            serde_json::to_string(&settings).expect("serialises")
        );
        assert!(!shown.contains("very-secret") && !shown.contains("AKID"));
        for bad in [
            when.to_owned(),
            format!("{when}dir = \"backups\""),
            format!("{on}keep = 0"),
            format!("{on}keep_days = 0"),
            format!("{on}keep = 2\nkeep_days = 2"),
            format!("{on}{bucket}endpoint = \"https://s3.example.com\""),
            format!("{when}{bucket}endpoint = \"https://a:b@s3.example.com\""),
            format!("{on}work_dir = \"{dir}\""),
            format!("{when}work_dir = \"work\"\n{bucket}endpoint = \"https://s3.example.com\""),
        ] {
            let error = from_toml(&format!("{key}{bad}")).expect_err(&bad);
            assert!(matches!(error, Error::Config(_)), "{bad}: {error}");
        }
        for bad in ["4", "10081"] {
            let bad = format!("[approvals]\nnotice_interval_minutes = {bad}");
            assert!(from_toml(&bad).is_err(), "{bad}");
        }
    }

    /// Decided by the owner (seventy-ninth review BT5): whoever turns requests on is told of them.
    #[test]
    fn deciders_are_told_unless_a_setting_says_not_to() {
        assert!(Settings::default().approvals.notices);
        assert!(from_toml("").expect("nothing said").approvals.notices);
        let off = from_toml("[approvals]\nnotices = false").expect("valid");
        assert!(!off.approvals.notices);
    }

    #[test]
    fn a_day_of_the_site_assistant_has_a_limit_a_setting_moves() {
        assert_eq!(
            Settings::default().ai.site_assistant_daily_tokens(),
            500_000
        );
        let set = |tokens: u64| from_toml(&format!("[ai]\nsite_assistant_daily_tokens = {tokens}"));
        let more = set(2_000_000).expect("valid");
        assert_eq!(more.ai.site_assistant_daily_tokens(), 2_000_000);
        set(SITE_ASSISTANT_LEAST_TOKENS).expect("one answer");
        let refused = set(SITE_ASSISTANT_LEAST_TOKENS - 1).expect_err("none");
        assert!(refused.to_string().contains("site_assistant_daily_tokens"));
    }

    /// Somebody may choose the address that is the default; not saying any stays refused.
    #[test]
    fn production_is_told_its_address_even_if_it_is_the_default() {
        let production = "[app]\nenvironment = \"production\"\nallow_insecure_base_url = true\n";
        let rest = "[http]\nbehind_proxy = false\n";
        let error = from_toml(&format!("{production}{rest}")).expect_err("no address");
        assert!(error.to_string().contains("app.base_url must be set"));
        let default = Settings::default().app.base_url;
        let chosen = format!("{production}base_url = \"{default}\"\n{rest}");
        from_toml(&chosen).expect("chosen");
        let plain = chosen.replace("allow_insecure_base_url = true\n", "");
        from_toml(&plain).expect_err("plain http is not accepted by itself");
    }

    #[test]
    fn a_catalogue_is_an_https_file_or_a_folder_with_a_key() {
        let quoted = format!("\"{}\"", "ab".repeat(32));
        let settings = |address: &str, keys: &str| {
            from_toml(&format!(
                "[plugins.catalogue]\naddress = \"{address}\"\nkeys = [{keys}]"
            ))
        };
        let official = Settings::default().plugins.catalogue;
        assert!(official.is_official() && official.place() == "corlith.org");
        official.validate().expect("the default");
        let folder = if cfg!(windows) {
            "C:/srv/catalogue"
        } else {
            "/srv/catalogue"
        };
        for good in ["https://example.org/plugins/index.json", folder] {
            settings(good, &quoted).expect(good);
            let error = settings(good, "").expect_err("no key").to_string();
            assert!(error.contains("keys must name"), "{error}");
        }
        for bad in [
            "",
            "http://example.org/index.json",
            "https://example.org",
            "https://example.org/",
            "https://example.org/plugins/",
            "https://example.org:8443/index.json",
            "https://user@example.org/index.json",
            "https://example.org/index.json?a=b",
            "https://example.org/../index.json",
            "https://localhost/index.json",
            "file:///srv/catalogue",
            "srv/catalogue",
        ] {
            assert!(settings(bad, &quoted).is_err(), "{bad}");
        }
        assert!(settings("/srv/catalogue", "\"abc\"").is_err());
        let off = "[plugins.catalogue]\nenabled = false\naddress = \"\"";
        from_toml(off).expect("switched off, nothing is checked");
        assert!(from_toml("[plugins.catalogue]\nadress = \"x\"").is_err());
    }

    #[test]
    fn keys_that_come_with_corlith_can_be_left_out_and_no_setting_names_them() {
        let mut plugins = PluginSettings {
            trusted_keys: vec!["own".into()],
            ..PluginSettings::default()
        };
        plugins.official.publisher_keys = vec!["official".into()];
        assert_eq!(plugins.all_trusted_keys(), ["own", "official"]);
        plugins.trust_official_publisher = false;
        assert_eq!(plugins.all_trusted_keys(), ["own"]);
        let named = from_toml("[plugins.official]\npublisher_keys = [\"x\"]");
        assert!(named.map_or(true, |s| s.plugins.official == OfficialKeys::default()));
    }

    #[test]
    fn the_media_section_is_read_and_its_secret_never_shown() {
        let settings = from_toml(
            "[media]\npublic_backend = \"s3\"\n[media.s3]\nendpoint = \"http://127.0.0.1:9\"\n\
             secret_access_key = \"hunter2\"\n",
        )
        .expect("loads");
        assert_eq!(
            settings.media.get("public_backend"),
            Some(&serde_json::json!("s3"))
        );
        assert_eq!(
            settings.media.to_value()["s3"]["secret_access_key"],
            "hunter2"
        );
        let shown = format!("{settings:?} {}", serde_json::json!(settings));
        assert!(!shown.contains("hunter2"), "{shown}");
        assert!(shown.contains("http://127.0.0.1:9"));
    }

    #[test]
    fn the_api_is_off_by_default_and_its_bounds_are_checked() {
        let settings = Settings::default();
        assert!(!settings.api.enabled);
        assert!(settings.api.cors_origins.is_empty());
        let settings =
            from_toml("[api]\nenabled = true\ncors_origins = [\"https://app.example.org\"]\n")
                .expect("loads");
        assert!(settings.api.enabled);
        for bad in [
            "[api]\nrequests_per_minute = 0\n",
            "[api]\nclient_requests_per_minute = 0\n",
            "[api]\nmax_body_bytes = 10\n",
            "[api]\nunknown_key = 1\n",
        ] {
            assert!(from_toml(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn defaults_are_valid_for_development() {
        let settings = Settings::default();
        settings.validate().expect("defaults validate");
        assert!(
            !settings.plugins.allow_unsigned,
            "unsigned plugins must be opt-in"
        );
        assert_eq!(settings.app.name, brand::NAME);
        assert!(!settings.app.environment.is_production());
    }

    #[test]
    fn file_values_override_defaults() {
        let settings = from_toml(
            r#"
            [app]
            name = "My Site"
            [database]
            max_connections = 3
            [ai]
            model = "some-model"
            "#,
        )
        .expect("loads");
        assert_eq!(settings.app.name, "My Site");
        assert_eq!(settings.database.max_connections, 3);
        assert_eq!(settings.ai.model.as_deref(), Some("some-model"));
        assert_eq!(settings.http, HttpSettings::default());
    }

    #[test]
    fn missing_file_falls_back_to_defaults() {
        let settings = checked(Figment::from(Toml::file("does-not-exist.toml"))).expect("loads");
        assert_eq!(settings.storage, StorageSettings::default());
        assert_eq!(settings.assets, AssetSettings::default());
    }

    #[test]
    fn rejects_malformed_values() {
        assert!(matches!(
            from_toml("[database]\nmax_connections = \"many\""),
            Err(Error::Config(_))
        ));
        assert!(from_toml("[app]\nbase_url = \"http://x/\"").is_err());
        assert!(from_toml("[database]\nurl = \"\"").is_err());
        assert!(from_toml("[database]\nmax_connections = 0").is_err());
        assert!(from_toml("[database]\nconnect_timeout_secs = 0").is_err());
        assert_eq!(Settings::default().database.connect_timeout_secs, 10);
        assert!(from_toml("[plugins]\nfuel_per_call = 0").is_err());
        assert!(from_toml("[plugins]\nmax_memory_bytes = 0").is_err());
        assert!(from_toml("[plugins]\ncall_timeout_ms = 0").is_err());
    }

    #[test]
    fn ai_provider_settings() {
        let settings = from_toml(
            "[ai]\nprovider = \"openai_compatible\"\nbase_url = \" http://127.0.0.1:11434/v1 \"\nmodel = \"qwen\"\ntool_calling = \"prompted\"\ntimeout_secs = 30\nmax_retries = 1",
        )
        .expect("loads");
        assert_eq!(settings.ai.provider, AiProvider::OpenaiCompatible);
        assert_eq!(settings.ai.tool_calling, AiToolCalling::Prompted);
        assert_eq!(settings.ai.base_url(), Some("http://127.0.0.1:11434/v1"));
        assert_eq!(settings.ai.api_key(), None);
        assert_eq!(settings.ai.timeout_secs, Some(30));
        assert_eq!(settings.ai.max_retries, Some(1));
        assert_eq!(AiSettings::default().provider, AiProvider::Anthropic);
        assert_eq!(AiSettings::default().tool_calling, AiToolCalling::Native);

        for bad in [
            "[ai]\nprovider = \"openai_compatible\"\nmodel = \"m\"",
            "[ai]\nprovider = \"openai_compatible\"\napi_key = \"k\"",
            "[ai]\nprovider = \"nope\"",
            "[ai]\ntimeout_secs = 0",
            "[ai]\nbase_url = \"ftp://x\"",
            "[ai]\nbase_url = \"http://user:pw@x\"",
            "[ai]\nbase_url = \"http://\"",
            "[ai]\nbase_url = \"http://[::1\"",
            "[ai]\nbase_url = \"http://a b\"",
        ] {
            let error = from_toml(bad).expect_err(bad);
            assert!(matches!(error, Error::Config(_)), "{bad}: {error}");
        }
        // Unconfigured openai_compatible is simply disabled, not an error.
        assert!(from_toml("[ai]\nprovider = \"openai_compatible\"").is_ok());
    }

    /// The data policy: unpublished content and personal data are denied to every provider unless
    /// a list says otherwise, a list replaces the default, a class not known stops the start, and
    /// a provider is the site's own only by its given address.
    #[test]
    fn ai_data_policy_settings() {
        let denied = [DataClass::UnpublishedContent, DataClass::PersonalData];
        let default = AiDataSettings::default();
        assert!(!AiSettings::default().self_hosted);
        for class in DataClass::ALL {
            let own = !denied.contains(&class);
            let outside = own && class != DataClass::Configuration;
            assert_eq!(default.outside.contains(&class), outside, "{class:?}");
            assert_eq!(default.self_hosted.contains(&class), own, "{class:?}");
            assert_eq!(serde_json::json!(class), class.as_str());
        }
        let settings = from_toml(
            "[ai]\nbase_url = \"http://127.0.0.1:8000/v1\"\nself_hosted = true\n\
             [ai.data]\nself_hosted = [\"personal_data\"]\noutside = []",
        )
        .expect("loads");
        assert!(settings.ai.self_hosted);
        assert_eq!(settings.ai.data.self_hosted, [DataClass::PersonalData]);
        assert_eq!(settings.ai.data.outside, []);
        for bad in [
            "[ai]\nself_hosted = true",
            "[ai.data]\noutside = [\"everything\"]",
            "[ai.data]\noutsid = []",
        ] {
            assert!(from_toml(bad).is_err(), "{bad}");
        }
    }

    const TWO: &str = "[ai]\nprovider = \"anthropic\"\napi_key = \"key-of-the-vendor\"\n\
        site_assistant_provider = \"local\"\n\
        [ai.providers.local]\nprovider = \"openai_compatible\"\n\
        base_url = \"http://127.0.0.1:8000/v1\"\nmodel = \"m\"\napi_key = \"key-of-the-local\"\n\
        data = [\"configuration\"]\n\
        [ai.providers.other]\nprovider = \"anthropic\"\n";

    /// Each user of a model has one provider, with that provider's own policy; without a choice it
    /// is the one of `[ai]`, as it was before there were more.
    #[test]
    fn each_user_of_a_model_has_the_provider_named_for_it() {
        let ai = from_toml(TWO).expect("loads").ai;
        let site = ai.source_for(ModelUser::SiteAssistant).expect("named");
        assert_eq!(site.name(), Some("local"));
        assert_eq!(site.may_receive(), [DataClass::Configuration]);
        assert_eq!(site.data_setting(), "ai.providers.local.data");
        assert_eq!(site.key_variable(), "CORLITH_AI__PROVIDERS__LOCAL__API_KEY");
        assert_eq!(site.connection().api_key(), Some("key-of-the-local"));
        assert_eq!(site.connection().model.as_deref(), Some("m"));
        let plugin = ai.source_for(ModelUser::PluginAssistant).expect("own");
        assert_eq!(plugin.name(), None);
        assert_eq!(plugin.data_setting(), "ai.data.outside");
        assert_eq!(plugin.may_receive(), AiDataSettings::default().outside);
        assert_eq!(plugin.connection().api_key(), Some("key-of-the-vendor"));
        let names: Vec<_> = ai
            .sources()
            .iter()
            .map(|source| source.name().map(str::to_owned))
            .collect();
        assert_eq!(names, [None, Some("local".into()), Some("other".into())]);

        let alone = AiSettings::default();
        for user in ModelUser::ALL {
            assert_eq!(alone.source_for(user).expect("own"), alone.own_source());
        }
    }

    /// A named provider without a list may be sent nothing of the site, whatever `[ai.data]` allows
    /// and wherever it runs; it cannot be called the site's own to get more.
    #[test]
    fn a_named_provider_without_a_policy_gets_the_strictest() {
        let open = "[ai.data]\noutside = [\"configuration\", \"unpublished_content\"]\n\
                    self_hosted = [\"configuration\", \"unpublished_content\"]\n";
        let settings = from_toml(&format!("{TWO}{open}")).expect("loads");
        let other = settings.ai.named_source("other").expect("there");
        assert_eq!(other.may_receive(), []);
        assert_eq!(other.connection().data.outside, []);
        assert_eq!(other.connection().data.self_hosted, []);
        assert!(from_toml(&format!("{TWO}self_hosted = true")).is_err());
    }

    /// A choice that names no provider, a provider that cannot be reached, a name no environment
    /// variable can hold and a setting nobody knows stop the start, naming the section.
    #[test]
    fn named_providers_are_checked_at_the_start() {
        let local = "[ai.providers.local]\nprovider = \"openai_compatible\"\nmodel = \"m\"\n";
        for (bad, needle) in [
            (
                "[ai]\nsite_assistant_provider = \"nobody\"".to_owned(),
                "ai.site_assistant_provider",
            ),
            (
                "[ai]\nplugin_assistant_provider = \"nobody\"".to_owned(),
                "ai.plugin_assistant_provider",
            ),
            (local.to_owned(), "ai.providers.local.base_url"),
            (
                local.replace("model = \"m\"", "base_url = \"https://x/v1\""),
                "ai.providers.local.model",
            ),
            (
                format!("{local}base_url = \"ftp://x\""),
                "ai.providers.local.base_url",
            ),
            (
                format!("{local}base_url = \"https://x/v1\"\ntimeout_secs = 0"),
                "ai.providers.local.timeout_secs",
            ),
            (
                format!("{local}base_url = \"https://x/v1\"\ndata = [\"all\"]"),
                "all",
            ),
            (
                format!("{local}base_url = \"https://x/v1\"\nurl = \"y\""),
                "url",
            ),
            ("[ai.providers.local]\nmodel = \"m\"".to_owned(), "provider"),
            (
                "[ai.providers.\"a.b\"]\nprovider = \"anthropic\"".to_owned(),
                "a.b",
            ),
            (
                "[ai.providers.a__b]\nprovider = \"anthropic\"".to_owned(),
                "a__b",
            ),
            (
                "[ai.providers.a_]\nprovider = \"anthropic\"".to_owned(),
                "a_",
            ),
        ] {
            let error = from_toml(&bad).expect_err(&bad).to_string();
            assert!(error.contains(needle), "{bad}: {error}");
        }
        let remote = format!("{PRODUCTION}{local}base_url = \"http://gpu.internal/v1\"\n");
        let error = from_toml(&remote).expect_err("plain http").to_string();
        assert!(
            error.contains("ai.providers.local.base_url uses plain http"),
            "{error}"
        );
        from_toml(&format!("{remote}allow_insecure_http = true")).expect("said so");
    }

    /// The keys of the providers are in no printed or written form of the settings, nor in what is
    /// said of a value that cannot be read.
    #[test]
    fn the_keys_of_model_providers_are_never_shown() {
        let settings = from_toml(TWO).expect("loads");
        let source = settings.ai.named_source("local").expect("there");
        let shown = format!("{settings:?} {source:?} {}", serde_json::json!(settings));
        assert!(!shown.contains("key-of-the"), "{shown}");
        for section in ["ai", "ai.providers.local"] {
            for key in ["918273645", "-918273645", "918273645.5", "true"] {
                let error = from_toml(&format!("[{section}]\napi_key = {key}\n"))
                    .expect_err("no text")
                    .to_string();
                assert!(!error.contains(key), "{error}");
                assert!(error.contains("must be text"), "{error}");
            }
        }
    }

    /// The settings production requires, as TOML.
    const PRODUCTION: &str = "[app]\nenvironment = \"production\"\nbase_url = \"https://site.example\"\n\
         [database]\nurl = \"postgres://u:p@db.internal/site\"\n\
         [http]\nbind = \"0.0.0.0:8080\"\nbehind_proxy = false\n";

    #[test]
    fn production_refuses_plain_http_to_remote_services() {
        let base = PRODUCTION;
        for ok in [
            "[ai]\nbase_url = \"https://models.example/v1\"",
            "[ai]\nbase_url = \"http://127.0.0.1:8000/v1\"",
            "[ai]\nbase_url = \"http://localhost:8000/v1\"",
            "[ai]\nbase_url = \"http://[::1]:8000/v1\"",
            "[ai]\nbase_url = \"http://gpu.internal/v1\"\nallow_insecure_http = true",
            "[ssr]\nenabled = true",
            "[ssr]\nenabled = true\nurl = \"http://render.internal:13714\"\nallow_insecure_http = true",
            "[ssr]\nurl = \"http://render.internal:13714\"",
        ] {
            assert!(from_toml(&format!("{base}{ok}")).is_ok(), "{ok}");
        }
        for bad in [
            "[ai]\nbase_url = \"http://gpu.internal/v1\"",
            "[ai]\nbase_url = \"http://127.0.0.1.example/v1\"",
            "[ssr]\nenabled = true\nurl = \"http://render.internal:13714\"",
        ] {
            let error = from_toml(&format!("{base}{bad}")).expect_err(bad);
            assert!(error.to_string().contains("plain http"), "{bad}: {error}");
        }
        // Development accepts plain http anywhere.
        assert!(from_toml("[ai]\nbase_url = \"http://gpu.internal/v1\"").is_ok());
    }

    #[test]
    fn ssr_settings() {
        let settings = Settings::default();
        assert!(!settings.ssr.enabled);
        assert_eq!(settings.ssr.url, "http://127.0.0.1:13714");
        for bad in [
            "[ssr]\nenabled = true\ntimeout_ms = 0",
            "[ssr]\nenabled = true\nmax_response_bytes = 0",
            "[ssr]\nenabled = true\nfailure_threshold = 0",
            "[ssr]\nenabled = true\nurl = \"127.0.0.1:13714\"",
        ] {
            assert!(from_toml(bad).is_err(), "{bad}");
        }
        assert!(is_loopback_host("[::1]"));
        assert!(is_loopback_host("LOCALHOST"));
        assert!(is_loopback_host("127.8.0.1"));
        assert!(!is_loopback_host("example.com"));
    }

    /// Owner decision (third review, design decision 1): upgrades stay automatic except for
    /// security-critical plugins, whose upgrades are staged for approval by default.
    #[test]
    fn upgrades_of_security_critical_plugins_are_staged_by_default() {
        assert_eq!(
            PluginSettings::default().install_gate,
            InstallGateSetting::StageSecurityCritical
        );
        assert_eq!(
            InstallGateSetting::default(),
            InstallGateSetting::StageSecurityCritical
        );
        for (text, setting) in [
            ("\"auto\"", InstallGateSetting::Auto),
            (
                "\"stage_security_critical\"",
                InstallGateSetting::StageSecurityCritical,
            ),
            ("\"stage_all\"", InstallGateSetting::StageAll),
        ] {
            assert_eq!(
                serde_json::from_str::<InstallGateSetting>(text).expect("parses"),
                setting
            );
        }
    }

    /// `plugins.release_age`: a soak period of 24 hours by default, validated at load.
    #[test]
    fn release_age_defaults_and_is_validated() {
        let defaults = Settings::default().plugins.release_age;
        assert_eq!(defaults.minimum_hours, 24);
        assert_eq!(defaults.undated, UndatedReleaseSetting::SoakFromArrival);
        assert!(defaults.overrides.is_empty() && defaults.registry_keys.is_empty());
        let key = "ab".repeat(32);
        let good = format!(
            "[plugins.release_age]\nminimum_hours = 48\nundated = \"review\"\n\
             registry_keys = [\"{key}\"]\n[plugins.release_age.overrides]\nfast = 0\nslow_one = 72"
        );
        let settings = from_toml(&good).expect("valid");
        let age = settings.plugins.release_age;
        assert_eq!(age.minimum_hours, 48);
        assert_eq!(age.undated, UndatedReleaseSetting::Review);
        assert_eq!(age.overrides.get("slow_one"), Some(&72));
        for bad in [
            "[plugins.release_age]\nminimum_hours = 100000",
            "[plugins.release_age]\nundated = \"sometimes\"",
            "[plugins.release_age]\nregistry_keys = [\"abc\"]",
            "[plugins.release_age.overrides]\n\"Not An Id\" = 1",
            "[plugins.release_age.overrides]\nfast = 100000",
        ] {
            assert!(from_toml(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn production_enforces_safety() {
        let base = PRODUCTION;
        assert!(from_toml(base).is_ok());
        // Required settings left at their development defaults are named.
        let error =
            from_toml("[app]\nenvironment = \"production\"\n[database]\nurl = \"postgres://x/y\"")
                .expect_err("no base url");
        assert!(
            error.to_string().contains("app.base_url must be set"),
            "{error}"
        );
        // The default database (a SQLite file) is fine in production; an in-memory one,
        // whose data the next restart loses, is not.
        let production = "[app]\nenvironment = \"production\"\nbase_url = \"https://s.example\"\n\
             [http]\nbind = \"0.0.0.0:8080\"\nbehind_proxy = false";
        let settings = from_toml(production).expect("the default SQLite file");
        assert_eq!(settings.database.url, "sqlite://storage/corlith.db");
        // Third review T15: every spelling of an in-memory database is one.
        for memory in [
            "sqlite::memory:",
            "sqlite://x.db?mode=memory",
            "sqlite:",
            "sqlite://",
            "sqlite:x.db?vfs=memdb",
            "SQLITE::MEMORY:",
            "sqlite://x.db?cache=shared&Mode=Memory",
        ] {
            let error = from_toml(&format!("{production}\n[database]\nurl = \"{memory}\""))
                .expect_err("in-memory SQLite");
            assert!(error.to_string().contains("in-memory SQLite"), "{error}");
            // Development and tests may use one.
            assert!(from_toml(&format!("[database]\nurl = \"{memory}\"")).is_ok());
        }
        for file in ["sqlite://storage/corlith.db", "sqlite:data.db?mode=rwc"] {
            from_toml(&format!("{production}\n[database]\nurl = \"{file}\""))
                .expect("a database file");
        }
        // The unused secret key is neither required nor a control; setting it is reported.
        let with_key = from_toml(&base.replace("[app]\n", "[app]\nsecret_key = \"short\"\n"))
            .expect("a short key is irrelevant");
        assert_eq!(with_key.ignored(), ["app.secret_key"]);
        assert!(Settings::default().ignored().is_empty());
        assert!(from_toml(&format!("{base}[plugins]\nallow_unsigned = true")).is_err());
        assert!(
            from_toml(&format!(
                "{base}[assets]\ndev_server_url = \"http://localhost:5173\""
            ))
            .is_err()
        );
    }

    /// Sixth review W6, seventh review X7: a production start with no trusted proxy may be
    /// behind a proxy it does not know, so every visitor would share one client identity:
    /// refused on every bind unless `http.behind_proxy = false` says otherwise.
    #[test]
    fn w6_production_on_an_internal_bind_needs_a_proxy_decision() {
        let base = "[app]\nenvironment = \"production\"\nbase_url = \"https://site.example\"\n";
        for bind in [
            "127.0.0.1:8080",
            "localhost:8080",
            "[::1]:8080",
            "10.0.0.5:8080",
            "172.16.3.4:80",
            "192.168.1.2:80",
            "169.254.1.1:80",
            "[fd00::1]:80",
            "[fe80::1]:80",
        ] {
            let error = from_toml(&format!("{base}[http]\nbind = \"{bind}\""))
                .expect_err("an internal bind with no trusted proxy");
            let message = error.to_string();
            assert!(
                message.contains("http.trusted_proxies") && message.contains("http.behind_proxy"),
                "{bind}: {message}"
            );
            // Named proxies, or an explicit `false`, are the two ways out.
            from_toml(&format!(
                "{base}[http]\nbind = \"{bind}\"\ntrusted_proxies = [\"10.0.0.0/16\"]"
            ))
            .expect("trusted proxies");
            from_toml(&format!(
                "{base}[http]\nbind = \"{bind}\"\nbehind_proxy = false"
            ))
            .expect("explicitly not behind a proxy");
            // `true` without naming the proxy does not answer the question.
            assert!(
                from_toml(&format!(
                    "{base}[http]\nbind = \"{bind}\"\nbehind_proxy = true"
                ))
                .is_err(),
                "{bind}"
            );
            // Development is not affected.
            from_toml(&format!("[http]\nbind = \"{bind}\"")).expect("development");
        }
        // Seventh review X7: a wildcard or public bind cannot be told apart from one behind a
        // proxy (a container listens on `0.0.0.0` behind one), so it needs the decision too.
        for bind in [
            "0.0.0.0:8080",
            "[::]:8080",
            "203.0.113.5:443",
            "[2001:db8::1]:443",
        ] {
            let error = from_toml(&format!("{base}[http]\nbind = \"{bind}\""))
                .expect_err("no proxy decision");
            assert!(error.to_string().contains("http.behind_proxy"), "{error}");
            from_toml(&format!(
                "{base}[http]\nbind = \"{bind}\"\nbehind_proxy = false"
            ))
            .expect("explicitly not behind a proxy");
        }
    }

    #[test]
    fn jobs_and_cache_defaults_are_safe_and_validated() {
        let settings = Settings::default();
        assert!(settings.jobs.workers);
        assert_eq!(settings.jobs.queues.get("default"), Some(&4));
        assert_eq!(settings.jobs.queues.get("mail_resets"), Some(&4));
        assert_eq!(settings.jobs.queues.get("backups"), Some(&1));
        assert_eq!(settings.jobs.retention.max_succeeded_per_type, 10_000);
        assert_eq!(settings.cache.backend, CacheBackendSetting::Chain);
        assert!(settings.cache.pages);
        assert_eq!(settings.cache.page_http_max_age_secs, 0);
        let parsed = from_toml(
            "[jobs]\nworkers = false\n[jobs.queues]\nmail = 3\n[jobs.retention]\ndead_days = 7\n\
             [cache]\nbackend = \"memory\"\npage_ttl_secs = 120\npage_http_max_age_secs = 60",
        )
        .expect("valid");
        assert!(!parsed.jobs.workers);
        // Settings layer: a queue named in the file overrides that queue only.
        assert_eq!(parsed.jobs.queues.get("mail"), Some(&3));
        assert_eq!(parsed.jobs.queues.get("default"), Some(&4));
        assert_eq!(parsed.jobs.retention.dead_days, 7);
        assert_eq!(parsed.jobs.retention.succeeded_hours, 24);
        assert_eq!(parsed.cache.backend, CacheBackendSetting::Memory);
        for bad in [
            "[jobs.queues]\nBad = 1",
            "[jobs.queues]\ndefault = 0",
            "[jobs.queues]\ndefault = 100000",
            "[jobs]\nlease_secs = 0",
            "[jobs]\nlease_secs = 10\nheartbeat_secs = 6",
            "[jobs]\nmax_attempts = 1000",
            "[jobs]\nmax_attempts = 0",
            "[jobs.retention]\ndead_days = 0",
            "[jobs.quotas]\nmodule_max_pending = 0",
            "[cache]\nbackend = \"redis\"",
            "[cache]\npage_ttl_secs = 0",
            "[cache]\nmemory_max_entry_bytes = 100000000",
            "[cache]\npage_ttl_secs = 10\npage_http_max_age_secs = 11",
        ] {
            let error = from_toml(bad).expect_err(bad);
            assert!(matches!(error, Error::Config(_)), "{bad}: {error}");
        }
    }
    #[test]
    fn trusted_proxies_parse_and_match() {
        let net = |text: &str| IpNetwork::parse(text).expect(text);
        let ip = |text: &str| text.parse::<std::net::IpAddr>().expect(text);
        assert!(net("10.0.0.0/8").contains(ip("10.200.1.2")));
        assert!(!net("10.0.0.0/8").contains(ip("11.0.0.1")));
        assert!(net("10.0.0.5").contains(ip("10.0.0.5")));
        assert!(!net("10.0.0.5").contains(ip("10.0.0.6")));
        assert!(
            net("10.0.0.5").contains(ip("::ffff:10.0.0.5")),
            "mapped IPv4"
        );
        assert!(net("::ffff:10.0.0.5").contains(ip("10.0.0.5")));
        assert!(net("fd00::/8").contains(ip("fd12::1")));
        assert!(!net("fd00::/8").contains(ip("fe80::1")));
        assert!(!net("10.0.0.0/8").contains(ip("fd00::1")));
        assert!(net("0.0.0.0/0").contains(ip("1.2.3.4")));
        assert!(net("::/0").contains(ip("2001:db8::1")));
        for bad in [
            "",
            "10.0.0.0/33",
            "fd00::/129",
            "10.0.0.0/x",
            "example.com",
            "10.0.0/8",
        ] {
            assert!(IpNetwork::parse(bad).is_err(), "{bad}");
        }
        assert!(
            HttpSettings::default().trusted_proxies.is_empty(),
            "no proxy is trusted by default"
        );
        let settings =
            from_toml("[http]\ntrusted_proxies = [\"10.0.0.0/16\", \"::1\"]").expect("valid");
        assert_eq!(settings.http.trusted_proxy_networks().len(), 2);
        let error =
            from_toml("[http]\ntrusted_proxies = [\"proxy.internal\"]").expect_err("refused");
        assert!(
            error.to_string().contains("http.trusted_proxies"),
            "{error}"
        );
    }
}
