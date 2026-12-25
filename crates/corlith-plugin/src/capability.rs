//! Capabilities: the only authority a plugin ever holds.
//!
//! A plugin requests capabilities in its manifest; the administrator grants them (all of
//! them, or the plugin does not start); the broker checks them on every host import. The
//! canonical string form (`entity:read:article`, `http:fetch:api.example.com`) is what
//! manifests, the state store and the consent screen use.

use std::collections::BTreeSet;
use std::fmt;
use std::net::IpAddr;
use std::str::FromStr;

use corlith_core::{Error, Identifier, Result, Text, msg};
use serde::{Deserialize, Serialize};

use crate::interface::InterfaceVersion;

/// One grantable permission for a plugin to use a host service.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Capability {
    /// `log`: write to the site log.
    Log,
    /// `kv`: the plugin's own key/value namespace.
    Kv,
    /// `entity:read:<type>`
    EntityRead(Identifier),
    /// `entity:write:<type>`
    EntityWrite(Identifier),
    /// `config:read`: the plugin's own configuration subtree.
    ConfigRead,
    /// `http:fetch:<host>`: outbound HTTPS to exactly this host name.
    HttpFetch(HostName),
    /// `visitor:read`: who the visitor is. Without it, access and listing hooks see only
    /// whether the visitor is signed in and which permissions on the hook's entity type
    /// they hold, and `page.props` comes without the visitor's menu
    /// ([`crate::hook_policy`]).
    VisitorRead,
    /// `records`: the plugin's own typed collections (`[records.<collection>]`).
    Records,
    /// `mail:send`: mail from the site's own address.
    MailSend,
    /// `jobs`: work done later and on a schedule.
    Jobs,
    /// `visits:read`: page views, without who viewed them.
    VisitsRead,
    /// `page:head`: titles, descriptions and other metadata of pages.
    PageHead,
    /// `page:pieces`: pieces an editor places on pages.
    PagePieces,
    /// `media:read`: the media library, private files included.
    MediaRead,
    /// `media:public`: the public files of the media library, and nothing else of it.
    MediaPublic,
    /// `media:write`: adding to and describing the media library.
    MediaWrite,
    /// `content:meta`: addresses, search metadata and redirects of content.
    ContentMeta,
    /// `redirect:<host>`: sending a visitor to exactly this host.
    Redirect(HostName),
    /// `accounts:sign_in`: signing visitors in through a provider the host verifies.
    AccountsSignIn,
    /// `accounts:roles`: giving the roles an administrator listed.
    AccountsRoles,
    /// `package:call:<id>`: asking another package for its actions.
    PackageCall(Identifier),
    /// `content:dates`: setting when content was made, and when it is published or taken back.
    ContentDates,
    /// `content:visible`: published content and terms, as the visitor of a request may see them.
    ContentVisible,
    /// `translations:publish`: publishing translations it writes.
    TranslationsPublish,
    /// `content:preview`: links that show unpublished versions.
    ContentPreview,
    /// `page:inspect`: reading finished public pages, from jobs.
    PageInspect,
    /// `uploads`: files visitors send with its forms.
    Uploads,
    /// `client:signals`: what tells people from machines.
    ClientSignals,
    /// `client:address`: the network address of a visitor.
    ClientAddress,
    /// `visitor:contact`: the name and address of the person asking.
    VisitorContact,
    /// `visitor:guest`: an id for a browser without an account.
    VisitorGuest,
    /// `visitor:returning`: remembering that a browser took part.
    VisitorReturning,
    /// `files:grant`: giving one person a private file.
    FilesGrant,
    /// `consent`: keeping what visitors agree to.
    Consent,
    /// `site:gate`: closing parts of the site.
    SiteGate,
    /// `redirects:rules`: redirect rules for missing pages.
    RedirectsRules,
    /// `links:short`: short links to other sites.
    LinksShort,
    /// `site:files`: the text files of the site.
    SiteFiles,
    /// `sitemap:pages`: its public pages in the sitemap.
    SitemapPages,
    /// `cards:visible`: cards a visitor may see.
    CardsVisible,
    /// `accounts:observe`: when accounts are made and used.
    AccountsObserve,
    /// `accounts:ask`: whether an account it knows may see an item, from jobs, and its name.
    AccountsAsk,
    /// `http:fetch:configured`: hosts an administrator typed into a setting.
    HttpFetchConfigured,
    /// `connections`: accounts of the site at other services.
    Connections,
    /// `links:results`: what the core found out about links.
    LinksResults,
}

/// What a capability weighs in the decision to enable a package: the consent screen shows them
/// in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Weight {
    /// Reads or changes the site's content, or learns of people.
    Data,
    /// Acts towards the outside or in the site's name: other services, mail, where visitors are
    /// led, what search engines read, who gets in.
    Reach,
    /// Works with what is the package's own.
    Own,
}

impl Capability {
    /// Which group of the consent screen it stands in. A capability [`is_sensitive`] flags is
    /// never [`Weight::Own`].
    ///
    /// [`is_sensitive`]: Self::is_sensitive
    pub fn weight(&self) -> Weight {
        match self {
            Self::EntityRead(_)
            | Self::EntityWrite(_)
            | Self::VisitorRead
            | Self::VisitsRead
            | Self::MediaRead
            | Self::MediaPublic
            | Self::MediaWrite
            | Self::ContentMeta
            | Self::ContentDates
            | Self::ContentVisible
            | Self::TranslationsPublish
            | Self::ContentPreview
            | Self::Uploads
            | Self::ClientSignals
            | Self::ClientAddress
            | Self::VisitorContact
            | Self::VisitorGuest
            | Self::VisitorReturning
            | Self::FilesGrant
            | Self::Consent
            | Self::CardsVisible
            | Self::AccountsSignIn
            | Self::AccountsRoles
            | Self::AccountsObserve
            | Self::AccountsAsk
            | Self::PageInspect
            | Self::LinksResults => Weight::Data,
            Self::HttpFetch(_)
            | Self::HttpFetchConfigured
            | Self::Connections
            | Self::PackageCall(_)
            | Self::MailSend
            | Self::Redirect(_)
            | Self::RedirectsRules
            | Self::LinksShort
            | Self::PageHead
            | Self::SiteFiles
            | Self::SitemapPages
            | Self::SiteGate => Weight::Reach,
            Self::Log
            | Self::Kv
            | Self::ConfigRead
            | Self::Records
            | Self::Jobs
            | Self::PagePieces => Weight::Own,
        }
    }

    /// Whether whoever granted `self` let the plugin do everything `other` lets it do: `other`
    /// is then no new right of an upgrade. It says nothing of what the broker allows: there each
    /// import names the capabilities it takes.
    pub fn includes(&self, other: &Self) -> bool {
        self == other || matches!((self, other), (Self::MediaRead, Self::MediaPublic))
    }

    /// Those of `requested` that `granted` covers, itself or by a right that
    /// [`includes`](Self::includes) it.
    pub fn covered(requested: &BTreeSet<Self>, granted: &BTreeSet<Self>) -> BTreeSet<Self> {
        let given = |asked: &&Self| granted.iter().any(|held| held.includes(asked));
        requested.iter().filter(given).cloned().collect()
    }

    /// The first interface version that has it.
    pub fn since(&self) -> InterfaceVersion {
        match self {
            Self::Log
            | Self::Kv
            | Self::EntityRead(_)
            | Self::EntityWrite(_)
            | Self::ConfigRead
            | Self::HttpFetch(_)
            | Self::VisitorRead => InterfaceVersion::V0_1,
            Self::Records
            | Self::MailSend
            | Self::Jobs
            | Self::VisitsRead
            | Self::PageHead
            | Self::PagePieces
            | Self::MediaRead
            | Self::MediaPublic
            | Self::MediaWrite
            | Self::ContentMeta
            | Self::Redirect(_)
            | Self::AccountsSignIn
            | Self::AccountsRoles
            | Self::ContentDates
            | Self::ContentVisible
            | Self::TranslationsPublish
            | Self::ContentPreview
            | Self::PageInspect
            | Self::Uploads
            | Self::ClientSignals
            | Self::ClientAddress
            | Self::VisitorContact
            | Self::VisitorGuest
            | Self::VisitorReturning
            | Self::FilesGrant
            | Self::Consent
            | Self::SiteGate
            | Self::RedirectsRules
            | Self::LinksShort
            | Self::SiteFiles
            | Self::SitemapPages
            | Self::CardsVisible
            | Self::AccountsObserve
            | Self::AccountsAsk
            | Self::HttpFetchConfigured
            | Self::Connections
            | Self::LinksResults
            | Self::PackageCall(_) => InterfaceVersion::V0_3,
        }
    }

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
            Self::Records => msg!("plugin-capability-records"),
            Self::MailSend => msg!("plugin-capability-mail-send"),
            Self::Jobs => msg!("plugin-capability-jobs"),
            Self::VisitsRead => msg!("plugin-capability-visits-read"),
            Self::PageHead => msg!("plugin-capability-page-head"),
            Self::PagePieces => msg!("plugin-capability-page-pieces"),
            Self::MediaRead => msg!("plugin-capability-media-read"),
            Self::MediaPublic => msg!("plugin-capability-media-public"),
            Self::MediaWrite => msg!("plugin-capability-media-write"),
            Self::ContentMeta => msg!("plugin-capability-content-meta"),
            Self::Redirect(host) => msg!("plugin-capability-redirect", host = host.to_string()),
            Self::AccountsSignIn => msg!("plugin-capability-accounts-sign-in"),
            Self::AccountsRoles => msg!("plugin-capability-accounts-roles"),
            Self::ContentDates => msg!("plugin-capability-content-dates"),
            Self::ContentVisible => msg!("plugin-capability-content-visible"),
            Self::TranslationsPublish => msg!("plugin-capability-translations-publish"),
            Self::ContentPreview => msg!("plugin-capability-content-preview"),
            Self::PageInspect => msg!("plugin-capability-page-inspect"),
            Self::Uploads => msg!("plugin-capability-uploads"),
            Self::ClientSignals => msg!("plugin-capability-client-signals"),
            Self::ClientAddress => msg!("plugin-capability-client-address"),
            Self::VisitorContact => msg!("plugin-capability-visitor-contact"),
            Self::VisitorGuest => msg!("plugin-capability-visitor-guest"),
            Self::VisitorReturning => msg!("plugin-capability-visitor-returning"),
            Self::FilesGrant => msg!("plugin-capability-files-grant"),
            Self::Consent => msg!("plugin-capability-consent"),
            Self::SiteGate => msg!("plugin-capability-site-gate"),
            Self::RedirectsRules => msg!("plugin-capability-redirects-rules"),
            Self::LinksShort => msg!("plugin-capability-links-short"),
            Self::SiteFiles => msg!("plugin-capability-site-files"),
            Self::SitemapPages => msg!("plugin-capability-sitemap-pages"),
            Self::CardsVisible => msg!("plugin-capability-cards-visible"),
            Self::AccountsObserve => msg!("plugin-capability-accounts-observe"),
            Self::AccountsAsk => msg!("plugin-capability-accounts-ask"),
            Self::HttpFetchConfigured => msg!("plugin-capability-http-fetch-configured"),
            Self::Connections => msg!("plugin-capability-connections"),
            Self::LinksResults => msg!("plugin-capability-links-results"),
            Self::PackageCall(id) => msg!("plugin-capability-package-call", package = id.as_str()),
        }
        .into()
    }

    /// Whether the capability lets the plugin change or exfiltrate site data, so the
    /// consent screen should highlight it.
    pub fn is_sensitive(&self) -> bool {
        matches!(
            self,
            Self::EntityRead(_)
                | Self::EntityWrite(_)
                | Self::HttpFetch(_)
                | Self::VisitorRead
                | Self::MailSend
                | Self::VisitsRead
                | Self::PageHead
                | Self::MediaRead
                | Self::MediaPublic
                | Self::MediaWrite
                | Self::ContentMeta
                | Self::Redirect(_)
                | Self::AccountsSignIn
                | Self::AccountsRoles
                | Self::ContentDates
                | Self::ContentVisible
                | Self::TranslationsPublish
                | Self::ContentPreview
                | Self::Uploads
                | Self::ClientAddress
                | Self::VisitorContact
                | Self::FilesGrant
                | Self::Consent
                | Self::SiteGate
                | Self::RedirectsRules
                | Self::LinksShort
                | Self::SiteFiles
                | Self::SitemapPages
                | Self::CardsVisible
                | Self::AccountsObserve
                | Self::AccountsAsk
                | Self::HttpFetchConfigured
                | Self::Connections
                | Self::PackageCall(_)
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
            Self::Records => f.write_str("records"),
            Self::MailSend => f.write_str("mail:send"),
            Self::Jobs => f.write_str("jobs"),
            Self::VisitsRead => f.write_str("visits:read"),
            Self::PageHead => f.write_str("page:head"),
            Self::PagePieces => f.write_str("page:pieces"),
            Self::MediaRead => f.write_str("media:read"),
            Self::MediaPublic => f.write_str("media:public"),
            Self::MediaWrite => f.write_str("media:write"),
            Self::ContentMeta => f.write_str("content:meta"),
            Self::Redirect(host) => write!(f, "redirect:{host}"),
            Self::AccountsSignIn => f.write_str("accounts:sign_in"),
            Self::AccountsRoles => f.write_str("accounts:roles"),
            Self::ContentDates => f.write_str("content:dates"),
            Self::ContentVisible => f.write_str("content:visible"),
            Self::TranslationsPublish => f.write_str("translations:publish"),
            Self::ContentPreview => f.write_str("content:preview"),
            Self::PageInspect => f.write_str("page:inspect"),
            Self::Uploads => f.write_str("uploads"),
            Self::ClientSignals => f.write_str("client:signals"),
            Self::ClientAddress => f.write_str("client:address"),
            Self::VisitorContact => f.write_str("visitor:contact"),
            Self::VisitorGuest => f.write_str("visitor:guest"),
            Self::VisitorReturning => f.write_str("visitor:returning"),
            Self::FilesGrant => f.write_str("files:grant"),
            Self::Consent => f.write_str("consent"),
            Self::SiteGate => f.write_str("site:gate"),
            Self::RedirectsRules => f.write_str("redirects:rules"),
            Self::LinksShort => f.write_str("links:short"),
            Self::SiteFiles => f.write_str("site:files"),
            Self::SitemapPages => f.write_str("sitemap:pages"),
            Self::CardsVisible => f.write_str("cards:visible"),
            Self::AccountsObserve => f.write_str("accounts:observe"),
            Self::AccountsAsk => f.write_str("accounts:ask"),
            Self::HttpFetchConfigured => f.write_str("http:fetch:configured"),
            Self::Connections => f.write_str("connections"),
            Self::LinksResults => f.write_str("links:results"),
            Self::PackageCall(id) => write!(f, "package:call:{id}"),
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
            (Some("records"), None, None) => Self::Records,
            (Some("mail"), Some("send"), None) => Self::MailSend,
            (Some("jobs"), None, None) => Self::Jobs,
            (Some("visits"), Some("read"), None) => Self::VisitsRead,
            (Some("page"), Some("head"), None) => Self::PageHead,
            (Some("page"), Some("pieces"), None) => Self::PagePieces,
            (Some("media"), Some("read"), None) => Self::MediaRead,
            (Some("media"), Some("public"), None) => Self::MediaPublic,
            (Some("media"), Some("write"), None) => Self::MediaWrite,
            (Some("content"), Some("meta"), None) => Self::ContentMeta,
            (Some("accounts"), Some("sign_in"), None) => Self::AccountsSignIn,
            (Some("accounts"), Some("roles"), None) => Self::AccountsRoles,
            (Some("content"), Some("dates"), None) => Self::ContentDates,
            (Some("content"), Some("visible"), None) => Self::ContentVisible,
            (Some("translations"), Some("publish"), None) => Self::TranslationsPublish,
            (Some("content"), Some("preview"), None) => Self::ContentPreview,
            (Some("page"), Some("inspect"), None) => Self::PageInspect,
            (Some("uploads"), None, None) => Self::Uploads,
            (Some("client"), Some("signals"), None) => Self::ClientSignals,
            (Some("client"), Some("address"), None) => Self::ClientAddress,
            (Some("visitor"), Some("contact"), None) => Self::VisitorContact,
            (Some("visitor"), Some("guest"), None) => Self::VisitorGuest,
            (Some("visitor"), Some("returning"), None) => Self::VisitorReturning,
            (Some("files"), Some("grant"), None) => Self::FilesGrant,
            (Some("consent"), None, None) => Self::Consent,
            (Some("site"), Some("gate"), None) => Self::SiteGate,
            (Some("redirects"), Some("rules"), None) => Self::RedirectsRules,
            (Some("links"), Some("short"), None) => Self::LinksShort,
            (Some("site"), Some("files"), None) => Self::SiteFiles,
            (Some("sitemap"), Some("pages"), None) => Self::SitemapPages,
            (Some("cards"), Some("visible"), None) => Self::CardsVisible,
            (Some("accounts"), Some("observe"), None) => Self::AccountsObserve,
            (Some("accounts"), Some("ask"), None) => Self::AccountsAsk,
            (Some("http"), Some("fetch"), Some("configured")) => Self::HttpFetchConfigured,
            (Some("connections"), None, None) => Self::Connections,
            (Some("links"), Some("results"), None) => Self::LinksResults,
            (Some("package"), Some("call"), Some(id)) => Self::PackageCall(
                Identifier::new(id).map_err(|_| invalid("the package id must be a key"))?,
            ),
            (Some("redirect"), Some(host), None) => {
                Self::Redirect(HostName::new(host).map_err(|error| invalid(&error))?)
            }
            (Some("entity"), Some(access @ ("read" | "write")), Some(entity_type)) => {
                let entity_type = Identifier::new(entity_type)
                    .map_err(|_| invalid("the entity type must be a key"))?;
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
            "records",
            "mail:send",
            "jobs",
            "visits:read",
            "page:head",
            "page:pieces",
            "media:read",
            "media:public",
            "media:write",
            "content:meta",
            "redirect:pay.example.com",
            "accounts:sign_in",
            "accounts:roles",
            "content:dates",
            "content:visible",
            "translations:publish",
            "content:preview",
            "page:inspect",
            "uploads",
            "client:signals",
            "client:address",
            "visitor:contact",
            "visitor:guest",
            "visitor:returning",
            "files:grant",
            "consent",
            "site:gate",
            "redirects:rules",
            "links:short",
            "site:files",
            "sitemap:pages",
            "cards:visible",
            "accounts:observe",
            "accounts:ask",
            "http:fetch:configured",
            "connections",
            "links:results",
            "package:call:tickets",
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
            // Nothing flagged stands among what is only the package's own.
            assert!(
                !capability.is_sensitive() || capability.weight() != Weight::Own,
                "{text}"
            );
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
            "records:other_plugin",
            "records:",
            "mail",
            "mail:read",
            "mail:send:all",
            "jobs:all",
            "visits",
            "visits:write",
            "page:html",
            "page:head:x",
            "media",
            "media:delete",
            "media:public:x",
            "content",
            "content:meta:article",
            "accounts",
            "accounts:create",
            "accounts:roles:administrator",
            "redirect",
            "redirect:",
            "redirect:*",
            "redirect:*.example.com",
            "redirect:127.0.0.1",
            "package",
            "package:call",
            "package:call:",
            "package:call:*",
            "package:call:a:b",
            "content:dates:x",
            "content:visible:term",
            "content:publish",
            "translations",
            "translations:write",
            "page:inspect:all",
            "uploads:read",
            "client",
            "client:ip",
            "visitor:contact:x",
            "visitor:guests",
            "files:read",
            "consent:write",
            "site",
            "site:gate:x",
            "redirects:rules:x",
            "links",
            "links:short:x",
            "site:files:x",
            "sitemap",
            "sitemap:pages:x",
            "cards",
            "cards:read",
            "accounts:observe:x",
            "connections:x",
            "links:results:x",
            "links:check",
            "package:list:tickets",
            "redirect:localhost",
            "redirect:pay.example.com:8443",
            "redirect:https://pay.example.com",
        ] {
            assert!(text.parse::<Capability>().is_err(), "{text:?} should fail");
        }
        assert!(serde_json::from_str::<Capability>("\"entity:read:*\"").is_err());
    }

    #[test]
    fn only_the_whole_library_includes_its_public_files() {
        let set = |all: &[&str]| -> BTreeSet<Capability> {
            all.iter()
                .map(|text| text.parse().expect("valid"))
                .collect()
        };
        let covered = |asked: &[&str], held: &[&str]| Capability::covered(&set(asked), &set(held));
        assert_eq!(
            covered(&["media:public", "log"], &["media:read", "kv"]),
            set(&["media:public"])
        );
        assert!(covered(&["media:read"], &["media:public", "media:write"]).is_empty());
        assert!(covered(&["media:public"], &["media:write"]).is_empty());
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
    fn new_capabilities_say_since_when_and_how_sensitive_they_are() {
        for (text, sensitive) in [
            ("records", false),
            ("jobs", false),
            ("page:pieces", false),
            ("mail:send", true),
            ("visits:read", true),
            ("page:head", true),
            ("media:read", true),
            ("media:public", true),
            ("media:write", true),
            ("content:meta", true),
            ("redirect:pay.example.com", true),
            ("accounts:sign_in", true),
            ("accounts:roles", true),
        ] {
            let capability: Capability = text.parse().expect(text);
            assert_eq!(capability.is_sensitive(), sensitive, "{text}");
            assert_eq!(capability.since(), InterfaceVersion::V0_3, "{text}");
        }
        assert_eq!(Capability::VisitorRead.since(), InterfaceVersion::V0_1);
        // Fetching from a host is not leave to send visitors there, nor the other way round.
        assert_ne!(
            "redirect:a.example".parse::<Capability>().expect("valid"),
            "http:fetch:a.example".parse::<Capability>().expect("valid")
        );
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
