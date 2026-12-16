//! Capabilities: the only authority a plugin ever holds.
//!
//! A plugin requests capabilities in its manifest; the administrator grants them (all of
//! them, or the plugin does not start); the broker checks them on every host import. The
//! canonical string form (`entity:read:article`, `http:fetch:api.example.com`) is what
//! manifests, the state store and the consent screen use.

use std::fmt;
use std::net::IpAddr;
use std::str::FromStr;

use corlith_core::{Error, MachineName, Result, Text, msg};
use serde::{Deserialize, Serialize};

/// One grantable permission for a plugin to use a host service.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Capability {
    /// `log`: write to the site log.
    Log,
    /// `kv`: the plugin's own key/value namespace.
    Kv,
    /// `entity:read:<type>`
    EntityRead(MachineName),
    /// `entity:write:<type>`
    EntityWrite(MachineName),
    /// `config:read`: the plugin's own configuration subtree.
    ConfigRead,
    /// `http:fetch:<host>`: outbound HTTPS to exactly this host name.
    HttpFetch(HostName),
    /// `visitor:read`: who the visitor is. Without it, access and listing hooks see only
    /// whether the visitor is signed in and which permissions on the hook's entity type
    /// they hold, and `page.props` comes without the visitor's menu
    /// ([`crate::hook_policy`]).
    VisitorRead,
}

impl Capability {
    /// Sentence shown on the consent screen when the administrator reviews a plugin.
    pub fn description(&self) -> Text {
        match self {
            Self::Log => msg!("plugin-capability-log"),
            Self::Kv => msg!("plugin-capability-kv"),
            Self::EntityRead(entity_type) => {
                msg!(
                    "plugin-capability-entity-read",
                    entity_type = entity_type.as_str()
                )
            }
            Self::EntityWrite(entity_type) => {
                msg!(
                    "plugin-capability-entity-write",
                    entity_type = entity_type.as_str()
                )
            }
            Self::ConfigRead => msg!("plugin-capability-config-read"),
            Self::HttpFetch(host) => msg!("plugin-capability-http-fetch", host = host.to_string()),
            Self::VisitorRead => msg!("plugin-capability-visitor-read"),
        }
        .into()
    }

    /// Whether the capability lets the plugin change or exfiltrate site data, so the
    /// consent screen should highlight it.
    pub fn is_sensitive(&self) -> bool {
        matches!(
            self,
            Self::EntityRead(_) | Self::EntityWrite(_) | Self::HttpFetch(_) | Self::VisitorRead
        )
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Log => f.write_str("log"),
            Self::Kv => f.write_str("kv"),
            Self::EntityRead(entity_type) => write!(f, "entity:read:{entity_type}"),
            Self::EntityWrite(entity_type) => write!(f, "entity:write:{entity_type}"),
            Self::ConfigRead => f.write_str("config:read"),
            Self::HttpFetch(host) => write!(f, "http:fetch:{host}"),
            Self::VisitorRead => f.write_str("visitor:read"),
        }
    }
}

impl FromStr for Capability {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        let invalid = |why: &str| {
            Error::invalid(
                "capabilities",
                msg!("plugin-capability-invalid", value = value, why = why),
            )
        };
        let mut parts = value.splitn(3, ':');
        let capability = match (parts.next(), parts.next(), parts.next()) {
            (Some("log"), None, None) => Self::Log,
            (Some("kv"), None, None) => Self::Kv,
            (Some("config"), Some("read"), None) => Self::ConfigRead,
            (Some("visitor"), Some("read"), None) => Self::VisitorRead,
            (Some("entity"), Some(access @ ("read" | "write")), Some(entity_type)) => {
                let entity_type = MachineName::new(entity_type)
                    .map_err(|_| invalid("the entity type must be a machine name"))?;
                // Account cards and any other closed type: only their own module reaches
                // them, never a plugin (eighteenth review J1).
                if corlith_core::is_closed_entity_type(entity_type.as_str()) {
                    return Err(invalid("this entity type is not available to plugins"));
                }
                if access == "read" {
                    Self::EntityRead(entity_type)
                } else {
                    Self::EntityWrite(entity_type)
                }
            }
            (Some("http"), Some("fetch"), Some(host)) => {
                Self::HttpFetch(HostName::new(host).map_err(|error| invalid(&error))?)
            }
            _ => return Err(invalid("unknown capability")),
        };
        Ok(capability)
    }
}

impl TryFrom<String> for Capability {
    type Error = Error;

    fn try_from(value: String) -> Result<Self> {
        value.parse()
    }
}

impl From<Capability> for String {
    fn from(capability: Capability) -> Self {
        capability.to_string()
    }
}

/// A lowercase DNS host name, as allowed in `http:fetch:<host>`.
///
/// IP literals, wildcards, ports, user info and trailing dots are refused: the allowlist
/// is matched exactly, and IP literals would bypass the private-address check's intent.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct HostName(String);

impl HostName {
    pub const MAX_LEN: usize = 253;

    pub fn new(value: impl Into<String>) -> std::result::Result<Self, String> {
        let value = value.into();
        if value.is_empty() || value.len() > Self::MAX_LEN {
            return Err("host names are 1-253 characters".to_owned());
        }
        if value.parse::<IpAddr>().is_ok()
            || value.starts_with('[')
            || value
                .split('.')
                .all(|label| !label.is_empty() && label.chars().all(|c| c.is_ascii_digit()))
        {
            return Err("IP address literals are not allowed; use a DNS name".to_owned());
        }
        let labels_ok = value.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        });
        if !labels_ok {
            return Err(
                "host names are dot-separated labels of lowercase letters, digits and `-`"
                    .to_owned(),
            );
        }
        if !value.contains('.') {
            return Err("host names must be fully qualified (contain a dot)".to_owned());
        }
        // The last label of a real public name is never all-numeric (that would be an
        // IPv4-ish shorthand such as `0x7f.1`), and `localhost`-style suffixes are refused.
        let tld = value.rsplit('.').next().unwrap_or_default();
        if tld.chars().all(|c| c.is_ascii_digit())
            || matches!(tld, "localhost" | "local" | "internal" | "localdomain")
        {
            return Err("host name does not name a public host".to_owned());
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for HostName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for HostName {
    type Error = String;

    fn try_from(value: String) -> std::result::Result<Self, String> {
        Self::new(value)
    }
}

impl From<HostName> for String {
    fn from(host: HostName) -> Self {
        host.0
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn parses_and_round_trips_every_form() {
        for text in [
            "log",
            "kv",
            "config:read",
            "visitor:read",
            "entity:read:article",
            "entity:write:content",
            "http:fetch:api.example.com",
            "http:fetch:a-b.c9.example.org",
        ] {
            let capability: Capability = text.parse().expect(text);
            assert_eq!(capability.to_string(), text);
            let json = serde_json::to_string(&capability).expect("serializes");
            assert_eq!(json, format!("\"{text}\""));
            assert_eq!(
                serde_json::from_str::<Capability>(&json).expect("deserializes"),
                capability
            );
            assert!(!capability.description().is_empty());
        }
    }

    #[test]
    fn rejects_malformed_capabilities() {
        for text in [
            "",
            "LOG",
            "log:extra",
            "kv:other_plugin",
            "config",
            "config:write",
            "entity:read",
            "entity:read:",
            "entity:read:*",
            "entity:read:Article",
            "entity:admin:content",
            "entity:read:a:b",
            "entity:read:card",
            "entity:write:card",
            "http:fetch",
            "http:fetch:",
            "http:fetch:*",
            "http:fetch:*.example.com",
            "http:fetch:127.0.0.1",
            "http:fetch:169.254.169.254",
            "http:fetch:[::1]",
            "http:fetch:::1",
            "http:fetch:2130706433",
            "http:fetch:localhost",
            "http:fetch:foo.localhost",
            "http:fetch:metadata.google.internal",
            "http:fetch:example.com:443",
            "http:fetch:user@example.com",
            "http:fetch:Example.com",
            "http:fetch:example.com.",
            "http:fetch:-bad.example.com",
            "http:fetch:exa mple.com",
            "http:fetch:0x7f.1",
            "filesystem",
            "net",
        ] {
            assert!(text.parse::<Capability>().is_err(), "{text:?} should fail");
        }
        assert!(serde_json::from_str::<Capability>("\"entity:read:*\"").is_err());
    }

    #[test]
    fn matching_is_exact() {
        let granted: BTreeSet<Capability> = ["entity:read:article", "http:fetch:api.example.com"]
            .into_iter()
            .map(|c| c.parse().expect("valid"))
            .collect();
        let check = |text: &str| granted.contains(&text.parse::<Capability>().expect("valid"));
        assert!(check("entity:read:article"));
        assert!(!check("entity:write:article"));
        assert!(!check("entity:read:page"));
        assert!(check("http:fetch:api.example.com"));
        assert!(!check("http:fetch:example.com"));
        assert!(!check("http:fetch:evil.api.example.com"));
        assert!(!check("http:fetch:api.example.com.evil.com"));
    }

    #[test]
    fn sensitivity_flags_data_access() {
        assert!(!Capability::Log.is_sensitive());
        assert!(!Capability::Kv.is_sensitive());
        assert!(!Capability::ConfigRead.is_sensitive());
        assert!(Capability::VisitorRead.is_sensitive());
        assert!(
            "visitor:write".parse::<Capability>().is_err()
                && "visitor:read:x".parse::<Capability>().is_err()
        );
        assert!(
            "entity:write:content"
                .parse::<Capability>()
                .expect("valid")
                .is_sensitive()
        );
        assert!(
            "http:fetch:a.example"
                .parse::<Capability>()
                .expect("valid")
                .is_sensitive()
        );
    }
}
